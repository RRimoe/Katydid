use crate::manifest::Manifest;
use serde::{Deserialize, Serialize};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GpuKind {
    #[default]
    None,
    Discrete,
    Integrated,
    Apple,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareInfo {
    pub os: String,
    pub arch: String,
    pub cpu_cores: usize,
    pub avx2: bool,
    pub total_ram_mb: u64,
    pub free_ram_mb: u64,
    pub gpu_name: Option<String>,
    #[serde(default)]
    pub gpu_kind: GpuKind,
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
    let (gpu_name, gpu_kind, total_vram_mb, free_vram_mb, accelerator) =
        detect_gpu(&os, &arch, avx2, total_ram_mb, free_ram_mb);

    let mut info = HardwareInfo {
        os,
        arch,
        cpu_cores,
        avx2,
        total_ram_mb,
        free_ram_mb,
        gpu_name,
        gpu_kind,
        total_vram_mb,
        free_vram_mb,
        accelerator,
        recommended_profile: "light".to_string(),
    };
    info.recommended_profile = recommend_profile(&info, manifest);
    info
}

pub fn own_vram_mb(hw: &HardwareInfo) -> u64 {
    let has_gpu = matches!(hw.accelerator.as_str(), "cuda" | "metal" | "vulkan");
    if has_gpu && matches!(hw.gpu_kind, GpuKind::Discrete | GpuKind::Apple) {
        hw.total_vram_mb
    } else {
        0
    }
}

pub fn recommend_profile(hw: &HardwareInfo, manifest: &Manifest) -> String {
    let vram = own_vram_mb(hw);
    if vram >= 11_000 && hw.total_ram_mb >= 14_000 && manifest.profile("high").is_some() {
        return "high".to_string();
    }
    if vram >= 6_000 && hw.total_ram_mb >= 8_000 && manifest.profile("balanced").is_some() {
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

type GpuDetection = (Option<String>, GpuKind, u64, u64, String);

fn detect_gpu(os: &str, arch: &str, avx2: bool, total_ram_mb: u64, free_ram_mb: u64) -> GpuDetection {
    if os == "macos" && arch == "arm64" {
        return (
            Some("Apple Silicon (Metal)".to_string()),
            GpuKind::Apple,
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
                    return (Some(parts[0].to_string()), GpuKind::Discrete, total, free, "cuda".to_string());
                }
            }
        }
    }

    if has_vulkan(os) {
        if let Some((name, kind, total, free)) = detect_vulkan_vram(free_ram_mb) {
            return (Some(name), kind, total, free, "vulkan".to_string());
        }
        return (Some("Vulkan GPU".to_string()), GpuKind::Integrated, 4096, 3072, "vulkan".to_string());
    }

    let cpu_accel = if avx2 { "cpu-avx2" } else { "cpu" }.to_string();
    (None, GpuKind::None, 0, 0, cpu_accel)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const VENDOR_NVIDIA: u32 = 0x10de;
#[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
const VENDOR_AMD: u32 = 0x1002;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const VENDOR_INTEL: u32 = 0x8086;

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const AMD_APU_DEVICES: &[u32] = &[
    0x15dd, 0x15d8, 0x1636, 0x164c, 0x1638, 0x15e7, 0x1681, 0x163f, 0x1506, 0x164e, 0x15bf, 0x15c8, 0x150e,
    0x1586, 0x13c0,
];

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn amd_name_is_discrete(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [" rx ", "radeon pro", " pro w", "radeon vii", "firepro", "instinct"]
        .iter()
        .any(|k| format!(" {n} ").contains(k))
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn classify_windows_adapter(vendor_id: u32, name: &str, dedicated_mb: u64) -> GpuKind {
    match vendor_id {
        VENDOR_NVIDIA => GpuKind::Discrete,
        VENDOR_INTEL if dedicated_mb >= 4096 => GpuKind::Discrete,
        VENDOR_AMD if amd_name_is_discrete(name) => GpuKind::Discrete,
        _ => GpuKind::Integrated,
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn classify_linux_drm(vendor_id: u32, device_id: u32, reports_vram_vendor: bool) -> GpuKind {
    if vendor_id == VENDOR_AMD && !AMD_APU_DEVICES.contains(&device_id) && reports_vram_vendor {
        GpuKind::Discrete
    } else {
        GpuKind::Integrated
    }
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

#[cfg(target_os = "windows")]
fn detect_vulkan_vram(free_ram_mb: u64) -> Option<(String, GpuKind, u64, u64)> {
    use std::ffi::c_void;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    struct Luid {
        low_part: u32,
        high_part: i32,
    }

    #[repr(C)]
    struct AdapterDesc1 {
        description: [u16; 128],
        vendor_id: u32,
        device_id: u32,
        sub_sys_id: u32,
        revision: u32,
        dedicated_video_memory: usize,
        dedicated_system_memory: usize,
        shared_system_memory: usize,
        adapter_luid: Luid,
        flags: u32,
    }

    #[link(name = "dxgi")]
    extern "system" {
        fn CreateDXGIFactory1(riid: *const Guid, factory: *mut *mut c_void) -> i32;
    }

    const IID_IDXGIFACTORY1: Guid = Guid {
        data1: 0x770aae78,
        data2: 0xf26f,
        data3: 0x4dba,
        data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
    };
    const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;

    type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
    type EnumAdapters1Fn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
    type GetDesc1Fn = unsafe extern "system" fn(*mut c_void, *mut AdapterDesc1) -> i32;

    let mut factory: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { CreateDXGIFactory1(&IID_IDXGIFACTORY1, &mut factory) };
    if hr < 0 || factory.is_null() {
        return None;
    }

    let mut best: Option<(u64, String, GpuKind, u64, u64)> = None;
    unsafe {
        let factory_vt = *(factory as *const *const *const c_void);
        let enum_adapters1: EnumAdapters1Fn = std::mem::transmute(*factory_vt.add(12));
        let release_factory: ReleaseFn = std::mem::transmute(*factory_vt.add(2));

        let mut idx = 0u32;
        loop {
            let mut adapter: *mut c_void = std::ptr::null_mut();
            if enum_adapters1(factory, idx, &mut adapter) < 0 || adapter.is_null() {
                break;
            }
            idx += 1;

            let adapter_vt = *(adapter as *const *const *const c_void);
            let get_desc1: GetDesc1Fn = std::mem::transmute(*adapter_vt.add(10));
            let release_adapter: ReleaseFn = std::mem::transmute(*adapter_vt.add(2));

            let mut desc: AdapterDesc1 = std::mem::zeroed();
            let ok = get_desc1(adapter, &mut desc) >= 0;
            release_adapter(adapter);

            if !ok || (desc.flags & DXGI_ADAPTER_FLAG_SOFTWARE) != 0 {
                continue;
            }
            let ded_mb = (desc.dedicated_video_memory as u64) / (1024 * 1024);
            let shared_mb = (desc.shared_system_memory as u64) / (1024 * 1024);
            let end = desc.description.iter().position(|&c| c == 0).unwrap_or(desc.description.len());
            let name = String::from_utf16_lossy(&desc.description[..end]).trim().to_string();
            let kind = classify_windows_adapter(desc.vendor_id, &name, ded_mb);
            let (total_mb, free_mb) = if kind == GpuKind::Discrete {
                (ded_mb, (ded_mb * 85) / 100)
            } else {
                let unified = (ded_mb + shared_mb).min((free_ram_mb * 60) / 100);
                (unified, (unified * 85) / 100)
            };
            if total_mb == 0 {
                continue;
            }
            let name = if name.is_empty() { "Vulkan GPU".to_string() } else { name };
            let discrete = u64::from(kind == GpuKind::Discrete);
            let rank = discrete.saturating_mul(1 << 40).saturating_add(total_mb);
            if best.as_ref().is_none_or(|b| rank > b.0) {
                best = Some((rank, name, kind, total_mb, free_mb));
            }
        }
        release_factory(factory);
    }

    best.map(|(_, name, kind, total, free)| (name, kind, total, free))
}

#[cfg(target_os = "linux")]
fn detect_vulkan_vram(_free_ram_mb: u64) -> Option<(String, GpuKind, u64, u64)> {
    let entries = std::fs::read_dir("/sys/class/drm").ok()?;
    let read_hex = |p: std::path::PathBuf| {
        std::fs::read_to_string(p)
            .ok()
            .and_then(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok())
            .unwrap_or(0)
    };
    let mut best: Option<(u64, GpuKind, u64, u64)> = None;
    for entry in entries.flatten() {
        let dev = entry.path().join("device");
        let Ok(total_str) = std::fs::read_to_string(dev.join("mem_info_vram_total")) else {
            continue;
        };
        let Ok(total_bytes) = total_str.trim().parse::<u64>() else {
            continue;
        };
        let total_mb = total_bytes / (1024 * 1024);
        if total_mb == 0 {
            continue;
        }
        let used_mb = std::fs::read_to_string(dev.join("mem_info_vram_used"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(|u| u / (1024 * 1024))
            .unwrap_or(total_mb / 6);
        let free_mb = total_mb.saturating_sub(used_mb);
        let kind = classify_linux_drm(
            read_hex(dev.join("vendor")),
            read_hex(dev.join("device")),
            dev.join("mem_info_vram_vendor").exists(),
        );
        let rank = u64::from(kind == GpuKind::Discrete).saturating_mul(1 << 40).saturating_add(total_mb);
        if best.is_none_or(|b| rank > b.0) {
            best = Some((rank, kind, total_mb, free_mb));
        }
    }
    best.map(|(_, kind, total, free)| ("Vulkan GPU".to_string(), kind, total, free))
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn detect_vulkan_vram(_free_ram_mb: u64) -> Option<(String, GpuKind, u64, u64)> {
    None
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
            gpu_kind: match accel {
                "cuda" => GpuKind::Discrete,
                "metal" => GpuKind::Apple,
                "vulkan" => GpuKind::Integrated,
                _ => GpuKind::None,
            },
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

    fn with_kind(mut hw: HardwareInfo, kind: GpuKind) -> HardwareInfo {
        hw.gpu_kind = kind;
        hw
    }

    #[test]
    fn shared_memory_of_integrated_graphics_is_not_vram() {
        let m = Manifest::bundled();
        let igpu = fake_hw("vulkan", 32768, 24000, 14745, 12533);
        assert_eq!(recommend_profile(&igpu, &m), "light");
        assert_eq!(recommend_profile(&fake_hw("vulkan", 65536, 50000, 16384, 13926), &m), "light");
        assert_eq!(recommend_profile(&fake_hw("cpu-avx2", 65536, 50000, 0, 0), &m), "light");
        assert_eq!(guard_profile("auto", &igpu, &m).effective_profile, "light");
        assert_eq!(guard_profile("balanced", &igpu, &m).effective_profile, "balanced");
    }

    #[test]
    fn discrete_vram_decides_the_profile() {
        let m = Manifest::bundled();
        let vk = |vram| with_kind(fake_hw("vulkan", 16384, 10000, vram, vram * 85 / 100), GpuKind::Discrete);
        assert_eq!(recommend_profile(&vk(8192), &m), "balanced");
        assert_eq!(recommend_profile(&vk(16384), &m), "high");
        assert_eq!(recommend_profile(&vk(4096), &m), "light");
        assert_eq!(recommend_profile(&fake_hw("cuda", 16384, 10000, 4096, 3500), &m), "light");
        assert_eq!(recommend_profile(&with_kind(fake_hw("cpu-avx2", 16384, 10000, 8192, 7000), GpuKind::Discrete), &m), "light");
    }

    #[test]
    fn apple_silicon_unified_memory_counts() {
        let m = Manifest::bundled();
        assert_eq!(recommend_profile(&fake_hw("metal", 8192, 4096, 5734, 2867), &m), "light");
        assert_eq!(recommend_profile(&fake_hw("metal", 16384, 8192, 11468, 5734), &m), "high");
        assert_eq!(recommend_profile(&with_kind(fake_hw("metal", 16384, 8192, 11468, 5734), GpuKind::Integrated), &m), "light");
    }

    #[test]
    fn classifies_windows_adapters() {
        assert_eq!(classify_windows_adapter(0x8086, "Intel(R) Iris(R) Xe Graphics", 128), GpuKind::Integrated);
        assert_eq!(classify_windows_adapter(0x8086, "Intel(R) Arc(TM) Graphics", 128), GpuKind::Integrated);
        assert_eq!(classify_windows_adapter(0x8086, "Intel(R) Arc(TM) A770 Graphics", 16256), GpuKind::Discrete);
        assert_eq!(classify_windows_adapter(0x1002, "AMD Radeon(TM) Graphics", 512), GpuKind::Integrated);
        assert_eq!(classify_windows_adapter(0x1002, "AMD Radeon 780M Graphics", 8192), GpuKind::Integrated);
        assert_eq!(classify_windows_adapter(0x1002, "AMD Radeon(TM) 8060S Graphics", 16384), GpuKind::Integrated);
        assert_eq!(classify_windows_adapter(0x1002, "AMD Radeon RX 7800 XT", 16368), GpuKind::Discrete);
        assert_eq!(classify_windows_adapter(0x1002, "AMD Radeon RX 7600S", 8176), GpuKind::Discrete);
        assert_eq!(classify_windows_adapter(0x1002, "AMD Radeon PRO W7600", 8176), GpuKind::Discrete);
        assert_eq!(classify_windows_adapter(0x10de, "NVIDIA GeForce RTX 4060 Laptop GPU", 8188), GpuKind::Discrete);
        assert_eq!(classify_windows_adapter(0x4d4f4351, "Qualcomm(R) Adreno(TM) X1-85 GPU", 0), GpuKind::Integrated);
    }

    #[test]
    fn classifies_linux_amdgpu() {
        assert_eq!(classify_linux_drm(0x1002, 0x744c, true), GpuKind::Discrete);
        assert_eq!(classify_linux_drm(0x1002, 0x15bf, true), GpuKind::Integrated);
        assert_eq!(classify_linux_drm(0x1002, 0x1900, false), GpuKind::Integrated);
        assert_eq!(classify_linux_drm(0x8086, 0x56a0, true), GpuKind::Integrated);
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
