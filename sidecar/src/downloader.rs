use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadProgress {
    pub stage: String,
    pub profile_id: Option<String>,
    pub current_item: Option<String>,
    pub item_index: usize,
    pub item_count: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub percent: f64,
    pub speed_bps: u64,
    pub error: Option<String>,
}

impl Default for DownloadProgress {
    fn default() -> Self {
        Self {
            stage: "idle".to_string(),
            profile_id: None,
            current_item: None,
            item_index: 0,
            item_count: 0,
            bytes_done: 0,
            bytes_total: 0,
            percent: 0.0,
            speed_bps: 0,
            error: None,
        }
    }
}

pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn download_file(
    url: &str,
    dest: &Path,
    expected_sha256: &str,
    verify_hf_etag: bool,
    fallback_total: u64,
    label: &str,
    progress: &Arc<Mutex<DownloadProgress>>,
) -> Result<(), String> {
    if dest.exists() {
        if is_sha256_hex(expected_sha256) {
            if let Ok(actual) = sha256_file(dest) {
                if actual.eq_ignore_ascii_case(expected_sha256) {
                    return Ok(());
                }
            }
        } else if dest.metadata().map(|m| m.len() > 0).unwrap_or(false) {
            return Ok(());
        }
    }

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
    }

    let part_path = PathBuf::from(format!("{}.part", dest.display()));
    let existing = part_path.metadata().map(|m| m.len()).unwrap_or(0);

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(60))
        .build();

    let mut req = agent.get(url).set("User-Agent", "Katydid-Sidecar/0.1");
    if existing > 0 {
        req = req.set("Range", &format!("bytes={existing}-"));
    }

    let resp = req.call().map_err(|e| format!("download {label} failed: {e}"))?;
    let status = resp.status();
    let resumed = status == 206 && existing > 0;
    let content_len = resp
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let total = if resumed && content_len > 0 {
        existing + content_len
    } else if content_len > 0 {
        content_len
    } else {
        fallback_total
    };

    let hf_etag_sha = if verify_hf_etag {
        resp.header("X-Linked-Etag")
            .or_else(|| resp.header("ETag"))
            .map(|s| s.trim_matches('"').trim_start_matches("W/").trim_matches('"').to_string())
            .filter(|s| is_sha256_hex(s))
    } else {
        None
    };

    let mut file = if resumed {
        OpenOptions::new().append(true).open(&part_path)
    } else {
        File::create(&part_path)
    }
    .map_err(|e| format!("open part file failed: {e}"))?;

    let mut done = if resumed { existing } else { 0 };
    let started = Instant::now();
    let mut reader = resp.into_reader();
    let mut buf = [0u8; 65536];
    let mut last_tick = Instant::now();

    {
        let mut p = progress.lock().unwrap();
        p.stage = "downloading".to_string();
        p.current_item = Some(label.to_string());
        p.bytes_done = done;
        p.bytes_total = total;
        p.percent = if total > 0 { (done as f64 / total as f64) * 100.0 } else { 0.0 };
        p.error = None;
    }

    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("read stream failed: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| format!("write failed: {e}"))?;
        done += n as u64;
        if last_tick.elapsed() >= Duration::from_millis(200) {
            let secs = started.elapsed().as_secs_f64().max(0.05);
            let mut p = progress.lock().unwrap();
            p.bytes_done = done;
            p.bytes_total = total.max(done);
            p.percent = if p.bytes_total > 0 {
                (done as f64 / p.bytes_total as f64) * 100.0
            } else {
                0.0
            };
            p.speed_bps = ((done.saturating_sub(if resumed { existing } else { 0 })) as f64 / secs) as u64;
            last_tick = Instant::now();
        }
    }
    file.flush().map_err(|e| format!("flush failed: {e}"))?;
    drop(file);

    let check_hash = if is_sha256_hex(expected_sha256) {
        Some(expected_sha256.to_string())
    } else {
        hf_etag_sha
    };

    if let Some(expected) = check_hash {
        {
            let mut p = progress.lock().unwrap();
            p.stage = "verifying".to_string();
        }
        let actual = sha256_file(&part_path).map_err(|e| format!("sha256 failed: {e}"))?;
        if !actual.eq_ignore_ascii_case(&expected) {
            let _ = fs::remove_file(&part_path);
            return Err(format!(
                "SHA-256 mismatch for {label}: expected {expected}, got {actual}"
            ));
        }
    }

    fs::rename(&part_path, dest).map_err(|e| format!("finalize file failed: {e}"))?;
    Ok(())
}

pub fn resolve_github_asset(
    repo: &str,
    match_tokens: &[String],
    fallback_tokens: &[String],
) -> Result<(String, String), String> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(15))
        .build();
    let resp = agent
        .get(&url)
        .set("User-Agent", "Katydid-Sidecar/0.2")
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("GitHub release lookup failed for {repo}: {e}"))?;
    let body: Value = resp
        .into_json()
        .map_err(|e| format!("Invalid GitHub JSON for {repo}: {e}"))?;
    let assets = body
        .get("assets")
        .and_then(|a| a.as_array())
        .ok_or_else(|| format!("No release assets found in {repo}"))?;
    pick_github_asset(assets, match_tokens, fallback_tokens)
        .ok_or_else(|| format!("No matching release asset in {repo} for {match_tokens:?}"))
}

pub fn pick_github_asset(
    assets: &[Value],
    match_tokens: &[String],
    fallback_tokens: &[String],
) -> Option<(String, String)> {
    pick_github_asset_excluding(assets, match_tokens, fallback_tokens, &[])
}

const REJECTED_ASSET_SUFFIXES: [&str; 3] = [".sha256", ".sig", ".asc"];
const REJECTED_ASSET_TOKENS: [&str; 2] = ["debug", "-lib"];

fn asset_rejected(lower: &str, exclude_tokens: &[String]) -> bool {
    REJECTED_ASSET_SUFFIXES.iter().any(|s| lower.ends_with(s))
        || REJECTED_ASSET_TOKENS.iter().any(|t| lower.contains(t))
        || exclude_tokens
            .iter()
            .any(|t| !t.is_empty() && lower.contains(&t.to_lowercase()))
}

pub fn pick_github_asset_excluding(
    assets: &[Value],
    match_tokens: &[String],
    fallback_tokens: &[String],
    exclude_tokens: &[String],
) -> Option<(String, String)> {
    let find_with = |tokens: &[String]| -> Option<(String, String)> {
        if tokens.is_empty() {
            return None;
        }
        let tokens: Vec<String> = tokens.iter().map(|t| t.to_lowercase()).collect();
        assets
            .iter()
            .filter_map(|a| {
                let name = a.get("name").and_then(|v| v.as_str())?;
                let dl = a.get("browser_download_url").and_then(|v| v.as_str())?;
                let lower = name.to_lowercase();
                if asset_rejected(&lower, exclude_tokens) || !tokens.iter().all(|t| lower.contains(t)) {
                    return None;
                }
                Some((name.to_string(), dl.to_string()))
            })
            .min_by(|a, b| a.0.len().cmp(&b.0.len()).then_with(|| a.0.cmp(&b.0)))
    };
    find_with(match_tokens).or_else(|| find_with(fallback_tokens))
}

pub fn extract_archive(archive_path: &Path, dest_dir: &Path) -> Result<(), String> {
    let lower = archive_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_lowercase();
    if lower.ends_with(".zip") {
        return extract_zip(archive_path, dest_dir);
    }
    if lower.ends_with(".tar.bz2") || lower.ends_with(".tar.gz") || lower.ends_with(".tgz") || lower.ends_with(".tar.xz") {
        fs::create_dir_all(dest_dir).map_err(|e| format!("mkdir extract failed: {e}"))?;
        let mut cmd = Command::new("tar");
        cmd.arg("-xf").arg(archive_path).arg("-C").arg(dest_dir);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let out = cmd.output().map_err(|e| format!("tar launch failed: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "tar extract failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        return Ok(());
    }
    Err(format!("Unsupported archive format: {}", archive_path.display()))
}

pub fn extract_zip(archive_path: &Path, dest_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("mkdir extract failed: {e}"))?;
    let file = File::open(archive_path).map_err(|e| format!("open zip failed: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("invalid zip: {e}"))?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| format!("zip entry failed: {e}"))?;
        let Some(safe_path) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let out_path = dest_dir.join(safe_path);
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| format!("mkdir failed: {e}"))?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
            }
            let mut out = File::create(&out_path).map_err(|e| format!("create file failed: {e}"))?;
            io::copy(&mut entry, &mut out).map_err(|e| format!("extract failed: {e}"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Some(mode) = entry.unix_mode() {
                    let _ = fs::set_permissions(&out_path, fs::Permissions::from_mode(mode));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_exact_sha256() {
        let dir = std::env::temp_dir().join(format!("katydid-sha-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let file = dir.join("sample.bin");
        fs::write(&file, b"katydid").unwrap();
        let hash = sha256_file(&file).unwrap();
        assert_eq!(hash.len(), 64);
        assert!(is_sha256_hex(&hash));
        assert!(!is_sha256_hex("not-a-hash"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn picks_best_github_release_asset() {
        let assets = vec![
            serde_json::json!({ "name": "llama-b5400-bin-win-vulkan-x64.zip.sha256", "browser_download_url": "https://x/sha" }),
            serde_json::json!({ "name": "llama-b5400-bin-win-vulkan-x64.zip", "browser_download_url": "https://x/vulkan.zip" }),
            serde_json::json!({ "name": "llama-b5400-bin-win-cpu-x64.zip", "browser_download_url": "https://x/cpu.zip" }),
        ];
        let hit = pick_github_asset(
            &assets,
            &["bin-win-vulkan-x64.zip".into()],
            &["bin-win-cpu-x64.zip".into()],
        );
        assert_eq!(
            hit,
            Some(("llama-b5400-bin-win-vulkan-x64.zip".into(), "https://x/vulkan.zip".into()))
        );
        let fallback = pick_github_asset(
            &assets,
            &["bin-win-cuda-12".into()],
            &["bin-win-cpu-x64.zip".into()],
        );
        assert_eq!(
            fallback,
            Some(("llama-b5400-bin-win-cpu-x64.zip".into(), "https://x/cpu.zip".into()))
        );
    }

    fn sherpa_v1_13_8_assets() -> Vec<Value> {
        let v = "v1.13.8";
        let mut names = Vec::new();
        for build in ["Debug", "Release", "MinSizeRel", "RelWithDebInfo"] {
            for link in ["static", "shared"] {
                for crt in ["MD", "MT"] {
                    for tts in ["-no-tts", ""] {
                        for lib in ["-lib", ""] {
                            names.push(format!("sherpa-onnx-{v}-win-x64-{link}-{crt}-{build}{tts}{lib}.tar.bz2"));
                        }
                    }
                }
            }
        }
        for os in ["osx-universal2", "osx-arm64", "osx-x64", "linux-x64"] {
            for link in ["shared", "static"] {
                for tts in ["-no-tts", ""] {
                    for lib in ["-lib", ""] {
                        names.push(format!("sherpa-onnx-{v}-{os}-{link}{tts}{lib}.tar.bz2"));
                    }
                }
            }
        }
        for extra in [
            "linux-aarch64-static-lib",
            "linux-aarch64-static",
            "linux-aarch64-shared-cpu-lib",
            "linux-aarch64-shared-cpu",
            "win-x64-cuda",
            "linux-x64-gpu",
        ] {
            names.push(format!("sherpa-onnx-{v}-{extra}.tar.bz2"));
        }
        names.push(format!("sherpa-onnx-{v}-win-x64-jni.tar.bz2.sha256"));
        names
            .into_iter()
            .map(|n| serde_json::json!({ "name": n, "browser_download_url": format!("https://x/{n}") }))
            .collect()
    }

    fn picked(assets: &[Value], m: &[&str], f: &[&str], x: &[&str]) -> Option<String> {
        let own = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        pick_github_asset_excluding(assets, &own(m), &own(f), &own(x)).map(|(name, _)| name)
    }

    #[test]
    fn rejects_debug_and_lib_packages_with_loose_tokens() {
        let assets = sherpa_v1_13_8_assets();
        assert_eq!(
            assets[0]["name"],
            "sherpa-onnx-v1.13.8-win-x64-static-MD-Debug-no-tts-lib.tar.bz2"
        );
        assert_eq!(
            picked(&assets, &["win-x64", "static", ".tar.bz2"], &[], &[]).as_deref(),
            Some("sherpa-onnx-v1.13.8-win-x64-static-MD-Release.tar.bz2")
        );
        assert_eq!(
            picked(&assets, &["osx-universal2", ".tar.bz2"], &[], &[]).as_deref(),
            Some("sherpa-onnx-v1.13.8-osx-universal2-shared.tar.bz2")
        );
        assert_eq!(
            picked(&assets, &["linux-x64", "static", ".tar.bz2"], &[], &[]).as_deref(),
            Some("sherpa-onnx-v1.13.8-linux-x64-static.tar.bz2")
        );
        assert_eq!(picked(&assets, &["win-x64", "debug"], &[], &[]), None);
    }

    #[test]
    fn exclude_tokens_and_fallback_apply() {
        let assets = sherpa_v1_13_8_assets();
        assert_eq!(
            picked(&assets, &["win-x64-static-MT-Release"], &[], &[".tar.bz2"]),
            None
        );
        assert_eq!(
            picked(&assets, &["win-arm64"], &["linux-aarch64-static"], &["no-tts"]).as_deref(),
            Some("sherpa-onnx-v1.13.8-linux-aarch64-static.tar.bz2")
        );
        let reversed: Vec<Value> = assets.iter().rev().cloned().collect();
        assert_eq!(
            picked(&reversed, &["win-x64", "static", ".tar.bz2"], &[], &[]),
            picked(&assets, &["win-x64", "static", ".tar.bz2"], &[], &[])
        );
    }

    #[test]
    fn bundled_sherpa_targets_pick_their_pinned_asset() {
        let manifest = crate::manifest::Manifest::bundled();
        let assets = sherpa_v1_13_8_assets();
        for engine in ["parakeet", "kokoro"] {
            let rt = &manifest.runtimes[engine];
            assert_eq!(rt.version, "v1.13.8");
            for (key, target) in &rt.targets {
                let (name, url) = pick_github_asset_excluding(
                    &assets,
                    &target.asset_match,
                    &target.asset_fallback,
                    &target.asset_exclude,
                )
                .unwrap_or_else(|| panic!("{engine} {key}: no asset"));
                assert!(!name.contains("-lib") && !name.contains("Debug") && !name.contains("no-tts"), "{name}");
                assert!(url.ends_with(&name));
                let expected = match key.split('-').take(2).collect::<Vec<_>>().join("-").as_str() {
                    "windows-x64" => "sherpa-onnx-v1.13.8-win-x64-shared-MT-Release.tar.bz2",
                    "macos-arm64" | "macos-x64" => "sherpa-onnx-v1.13.8-osx-universal2-shared.tar.bz2",
                    "linux-x64" => "sherpa-onnx-v1.13.8-linux-x64-shared.tar.bz2",
                    other => panic!("unexpected target {other}"),
                };
                assert_eq!(name, expected, "{engine} {key}");
                assert_eq!(target.url, format!("https://github.com/k2-fsa/sherpa-onnx/releases/download/v1.13.8/{expected}"));
                assert!(is_sha256_hex(&target.sha256), "{engine} {key}");
            }
        }
    }

    #[test]
    fn llama_cuda_skips_cudart_archive() {
        let assets: Vec<Value> = [
            "cudart-llama-bin-win-cuda-12.4-x64.zip",
            "llama-b9000-bin-win-cuda-12.4-x64.zip",
            "llama-b9000-bin-win-vulkan-x64.zip",
        ]
        .iter()
        .map(|n| serde_json::json!({ "name": n, "browser_download_url": format!("https://x/{n}") }))
        .collect();
        let manifest = crate::manifest::Manifest::bundled();
        let target = &manifest.runtimes["llama.cpp"].targets["windows-x64-cuda"];
        let hit = pick_github_asset_excluding(&assets, &target.asset_match, &target.asset_fallback, &target.asset_exclude);
        assert_eq!(hit.map(|(n, _)| n).as_deref(), Some("llama-b9000-bin-win-cuda-12.4-x64.zip"));
    }
}
