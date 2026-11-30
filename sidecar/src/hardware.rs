use crate::manifest::Manifest;
use serde::{Deserialize, Serialize};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareInfo {
    pub os: String,
    pub arch: String,
    pub cpu_cores: usize,
    pub avx2: bool,
    pub total_ram_mb: u64,
    pub free_ram_mb: u64,
    pub gpu_name: Option<String>,
    pub total_vram_mb: u64,
    pub free_vram_mb: u64,
    pub accelerator: String,
    pub recommended_profile: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryGuardResult {
    pub requested_profile: String,
    pub effective_profile: String,
    pub downgraded: bool,
    pub reason: Option<String>,
    pub free_ram_mb: u64,
    pub free_vram_mb: u64,
}

pub fn detect(manifest: &Manifest) -> HardwareInfo {
    let os = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
    .to_string();

    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" }.to_string();
    let cpu_cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let avx2 = detect_avx2();
    let (total_ram_mb, free_ram_mb) = detect_ram_mb();
    let (gpu_name, total_vram_mb, free_vram_mb, accelerator) =
        detect_gpu(&os, &arch, avx2, total_ram_mb, free_ram_mb);

    let mut info = HardwareInfo {
        os,
        arch,
        cpu_cores,
        avx2,
        total_ram_mb,
        free_ram_mb,
        gpu_name,
        total_vram_mb,
        free_vram_mb,
        accelerator,
        recommended_profile: "light".to_string(),
    };
    info.recommended_profile = recommend_profile(&info, manifest);
    info
}

pub fn recommend_profile(hw: &HardwareInfo, manifest: &Manifest) -> String {
    let has_gpu = matches!(hw.accelerator.as_str(), "cuda" | "metal" | "vulkan");
    if has_gpu && hw.total_vram_mb >= 11_000 && hw.total_ram_mb >= 14_000 && manifest.profile("high").is_some() {
        return "high".to_string();
    }
    if has_gpu && hw.total_vram_mb >= 6_000 && hw.total_ram_mb >= 8_000 && manifest.profile("balanced").is_some() {
        return "balanced".to_string();
    }
    "light".to_string()
}

pub fn guard_profile(requested: &str, hw: &HardwareInfo, manifest: &Manifest) -> MemoryGuardResult {
    let target = if requested == "auto" {
        recommend_profile(hw, manifest)
    } else {
        requested.to_string()
    };

    let order = ["high", "balanced", "light"];
    let start_idx = order.iter().position(|&p| p == target).unwrap_or(2);
    let has_gpu = matches!(hw.accelerator.as_str(), "cuda" | "metal" | "vulkan");

    for &candidate in &order[start_idx..] {
        if let Some(p) = manifest.profile(candidate) {
            let ram_ok = hw.free_ram_mb >= p.min_free_ram_mb || candidate == "light";
            let vram_ok = p.min_free_vram_mb == 0 || (has_gpu && hw.free_vram_mb >= p.min_free_vram_mb);
            if ram_ok && vram_ok {
                let downgraded = candidate != target;
                let reason = if downgraded {
                    Some(format!(
                        "Memoria disponibile insufficiente per il profilo '{}' (RAM libera {} MB, VRAM libera {} MB): passaggio automatico a '{}' per evitare swap.",
                        target, hw.free_ram_mb, hw.free_vram_mb, candidate
                    ))
                } else {
                    None
                };
                return MemoryGuardResult {
                    requested_profile: target,
                    effective_profile: candidate.to_string(),
                    downgraded,
                    reason,
                    free_ram_mb: hw.free_ram_mb,
                    free_vram_mb: hw.free_vram_mb,
                };
            }
        }
    }

    MemoryGuardResult {
        requested_profile: target,
        effective_profile: "light".to_string(),
        downgraded: true,
        reason: Some("Passaggio automatico al profilo leggero per proteggere la memoria di sistema.".to_string()),
        free_ram_mb: hw.free_ram_mb,
        free_vram_mb: hw.free_vram_mb,
    }
}

fn detect_avx2() -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        std::arch::is_x86_feature_detected!("avx2")
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    {
        false
    }
}

#[cfg(target_os = "windows")]
fn detect_ram_mb() -> (u64, u64) {
    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }
    extern "system" {
        fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
    }
    let mut status = MemoryStatusEx {
        dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
        dw_memory_load: 0,
        ull_total_phys: 0,
        ull_avail_phys: 0,
        ull_total_page_file: 0,
        ull_avail_page_file: 0,
        ull_total_virtual: 0,
        ull_avail_virtual: 0,
        ull_avail_extended_virtual: 0,
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    if ok != 0 {
        (status.ull_total_phys / (1024 * 1024), status.ull_avail_phys / (1024 * 1024))
    } else {
        (8192, 4096)
    }
}

#[cfg(target_os = "linux")]
fn detect_ram_mb() -> (u64, u64) {
    let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let mut total = 8192u64;
    let mut avail = 4096u64;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            if let Some(kb) = rest.split_whitespace().next().and_then(|v| v.parse::<u64>().ok()) {
                total = kb / 1024;
            }
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            if let Some(kb) = rest.split_whitespace().next().and_then(|v| v.parse::<u64>().ok()) {
                avail = kb / 1024;
            }
        }
    }
    (total, avail)
}

#[cfg(target_os = "macos")]
fn detect_ram_mb() -> (u64, u64) {
    let total = run_quiet("sysctl", &["-n", "hw.memsize"])
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(|b| b / (1024 * 1024))
        .unwrap_or(8192);
    let free = total / 2;
    (total, free)
}

fn detect_gpu(os: &str, arch: &str, avx2: bool, total_ram_mb: u64, free_ram_mb: u64) -> (Option<String>, u64, u64, String) {
    if os == "macos" && arch == "arm64" {
        return (
            Some("Apple Silicon (Metal)".to_string()),
            (total_ram_mb * 7) / 10,
            (free_ram_mb * 7) / 10,
            "metal".to_string(),
        );
    }

    if let Some(out) = run_quiet(
        "nvidia-smi",
        &["--query-gpu=name,memory.total,memory.free", "--format=csv,noheader,nounits"],
    ) {
        if let Some(first) = out.lines().next() {
            let parts: Vec<&str> = first.split(',').map(|s| s.trim()).collect();
            if parts.len() >= 3 {
                let total = parts[1].parse::<u64>().unwrap_or(0);
                let free = parts[2].parse::<u64>().unwrap_or(0);
                if total > 0 {
                    return (Some(parts[0].to_string()), total, free, "cuda".to_string());
                }
            }
        }
    }

    if has_vulkan(os) {
        return (Some("Vulkan GPU".to_string()), 4096, 3072, "vulkan".to_string());
    }

    let cpu_accel = if avx2 { "cpu-avx2" } else { "cpu" }.to_string();
    (None, 0, 0, cpu_accel)
}

fn has_vulkan(os: &str) -> bool {
    if os == "windows" {
        std::path::Path::new(r"C:\Windows\System32\vulkan-1.dll").exists()
    } else if os == "linux" {
        std::path::Path::new("/usr/lib/x86_64-linux-gnu/libvulkan.so.1").exists()
            || std::path::Path::new("/usr/lib/libvulkan.so.1").exists()
    } else {
        false
    }
}

fn run_quiet(program: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let out = cmd.output().ok()?;
    if out.status.success() {
        String::from_utf8(out.stdout).ok()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_hw(accel: &str, total_ram: u64, free_ram: u64, total_vram: u64, free_vram: u64) -> HardwareInfo {
        HardwareInfo {
            os: "windows".into(),
            arch: "x64".into(),
            cpu_cores: 8,
            avx2: true,
            total_ram_mb: total_ram,
            free_ram_mb: free_ram,
            gpu_name: None,
            total_vram_mb: total_vram,
            free_vram_mb: free_vram,
            accelerator: accel.into(),
            recommended_profile: "light".into(),
        }
    }

    #[test]
    fn recommends_profiles_from_hardware() {
        let m = Manifest::bundled();
        assert_eq!(recommend_profile(&fake_hw("cpu-avx2", 8192, 5000, 0, 0), &m), "light");
        assert_eq!(recommend_profile(&fake_hw("cuda", 16384, 10000, 8192, 7000), &m), "balanced");
        assert_eq!(recommend_profile(&fake_hw("cuda", 32768, 24000, 16384, 14000), &m), "high");
        assert_eq!(recommend_profile(&fake_hw("metal", 16384, 11000, 11468, 7700), &m), "high");
    }

    #[test]
    fn anti_swap_downgrades_when_memory_tight() {
        let m = Manifest::bundled();
        let tight = fake_hw("cuda", 16384, 5000, 12288, 2500);
        let res = guard_profile("high", &tight, &m);
        assert!(res.downgraded);
        assert_eq!(res.effective_profile, "light");
        assert!(res.reason.is_some());

        let medium = fake_hw("cuda", 16384, 7000, 12288, 5000);
        let res2 = guard_profile("high", &medium, &m);
        assert!(res2.downgraded);
        assert_eq!(res2.effective_profile, "balanced");
    }
}
