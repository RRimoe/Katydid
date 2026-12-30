use crate::downloader::{self, DownloadProgress};
use crate::hardware::HardwareInfo;
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const MANIFEST_JSON: &str = include_str!("../../dub-manifest.json");
const YTDLP_RELEASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const YTDLP_SUMS: &str = "SHA2-256SUMS";
const YTDLP_CHECK_EVERY: Duration = Duration::from_secs(24 * 3600);
const YTDLP_SIZE: u64 = 41_000_000;

#[derive(Debug, Deserialize)]
pub struct DubManifest {
    pub targets: Vec<String>,
    pub files: Vec<DubFile>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DubFile {
    pub role: String,
    pub label: String,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub arch: String,
    pub url: String,
    pub path: String,
    #[serde(default)]
    pub extract_to: String,
    #[serde(default)]
    pub check: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub license: String,
}

impl DubFile {
    pub fn installed(&self, data_dir: &Path) -> bool {
        let probe = if self.check.is_empty() { &self.path } else { &self.check };
        let path = data_dir.join(probe);
        match path.metadata() {
            Ok(m) if self.check.is_empty() => m.len() == self.size_bytes,
            Ok(m) => m.len() > 0,
            Err(_) => false,
        }
    }
}

pub fn manifest() -> &'static DubManifest {
    static M: OnceLock<DubManifest> = OnceLock::new();
    M.get_or_init(|| serde_json::from_str(MANIFEST_JSON).expect("bundled dub-manifest.json must be valid"))
}

pub fn target_supported(target: &str) -> bool {
    manifest().targets.iter().any(|t| t == target)
}

pub fn needed(best_separation: bool, from_link: bool, hw: &HardwareInfo) -> Vec<&'static DubFile> {
    let separate = if best_separation { "separate-best" } else { "separate-fast" };
    manifest()
        .files
        .iter()
        .filter(|f| f.os.is_empty() || (f.os == hw.os && f.arch == hw.arch))
        .filter(|f| match f.role.as_str() {
            "ffmpeg" | "language" | "language-decoder" | "speakers" | "voice" | "voice-codec" | "timbre-encoder" | "timbre-encoder-data" | "timbre-decoder" | "timbre-decoder-data" => true,
            "deno" => from_link,
            role => role == separate,
        })
        .collect()
}

pub fn for_captions(from_link: bool, hw: &HardwareInfo) -> Vec<&'static DubFile> {
    let wanted = |f: &&DubFile| matches!(f.role.as_str(), "ffmpeg" | "language" | "language-decoder" | "separate-fast") || (from_link && f.role == "deno");
    manifest().files.iter().filter(|f| f.os.is_empty() || (f.os == hw.os && f.arch == hw.arch)).filter(wanted).collect()
}

pub fn missing_for_captions(data_dir: &Path, hw: &HardwareInfo) -> u64 {
    let files: u64 = for_captions(true, hw).iter().filter(|f| !f.installed(data_dir)).map(|f| f.size_bytes).sum();
    files + missing_ytdlp(data_dir)
}

pub fn listeners(timed: bool) -> Vec<&'static DubFile> {
    let wanted = |f: &&DubFile| matches!(f.role.as_str(), "listen" | "listen-audio") || (timed && f.role == "listen-times");
    manifest().files.iter().filter(wanted).collect()
}

pub fn missing_bytes(data_dir: &Path, best_separation: bool, hw: &HardwareInfo) -> u64 {
    let files: u64 = needed(best_separation, true, hw)
        .iter()
        .filter(|f| !f.installed(data_dir))
        .map(|f| f.size_bytes)
        .sum();
    files + missing_ytdlp(data_dir)
}

fn missing_ytdlp(data_dir: &Path) -> u64 {
    if ytdlp_path(data_dir).is_file() { 0 } else { YTDLP_SIZE }
}

pub fn role_path(data_dir: &Path, role: &str, hw: &HardwareInfo) -> Option<PathBuf> {
    manifest()
        .files
        .iter()
        .find(|f| f.role == role && (f.os.is_empty() || (f.os == hw.os && f.arch == hw.arch)))
        .map(|f| data_dir.join(if f.check.is_empty() { &f.path } else { &f.check }))
}

pub fn install(file: &DubFile, data_dir: &Path, progress: &Arc<Mutex<DownloadProgress>>) -> Result<(), String> {
    let dest = data_dir.join(&file.path);
    downloader::download_file(&file.url, &dest, &file.sha256, false, file.size_bytes, &file.label, progress)?;
    if !file.extract_to.is_empty() {
        downloader::extract_archive(&dest, &data_dir.join(&file.extract_to))?;
        let _ = fs::remove_file(&dest);
        make_executable(&data_dir.join(&file.check));
    } else if file.path.starts_with("tools/") {
        make_executable(&dest);
    }
    if file.installed(data_dir) {
        Ok(())
    } else {
        Err(format!("{} is not complete after the download", file.label))
    }
}

fn make_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o755));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

fn ytdlp_asset() -> &'static str {
    if cfg!(target_os = "windows") {
        "yt-dlp.exe"
    } else if cfg!(target_os = "macos") {
        "yt-dlp_macos"
    } else if cfg!(target_arch = "aarch64") {
        "yt-dlp_linux_aarch64"
    } else {
        "yt-dlp_linux"
    }
}

pub fn ytdlp_path(data_dir: &Path) -> PathBuf {
    data_dir.join("tools").join(ytdlp_asset())
}

fn recently_checked(stamp: &Path) -> bool {
    stamp
        .metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < YTDLP_CHECK_EVERY)
}

pub fn ensure_ytdlp(data_dir: &Path, force: bool, progress: &Arc<Mutex<DownloadProgress>>) -> Result<bool, String> {
    let path = ytdlp_path(data_dir);
    let stamp = data_dir.join("tools").join("yt-dlp.sha256");
    if path.is_file() && !force && recently_checked(&stamp) {
        return Ok(false);
    }
    let published = latest_ytdlp_sha();
    let sha = match published {
        Ok(s) => s,
        Err(_) if path.is_file() => return Ok(false),
        Err(e) => return Err(e),
    };
    let current = path.is_file().then(|| downloader::sha256_file(&path).ok()).flatten();
    let changed = current.as_deref() != Some(sha.as_str());
    if changed {
        let fresh = path.with_extension("new");
        let _ = fs::remove_file(&fresh);
        let _ = fs::remove_file(format!("{}.part", fresh.display()));
        let url = format!("{YTDLP_RELEASE}/{}", ytdlp_asset());
        downloader::download_file(&url, &fresh, &sha, false, YTDLP_SIZE, "yt-dlp", progress)?;
        make_executable(&fresh);
        fs::rename(&fresh, &path).map_err(|e| format!("yt-dlp cannot be replaced: {e}"))?;
    }
    fs::write(&stamp, &sha).map_err(|e| format!("yt-dlp stamp: {e}"))?;
    Ok(changed)
}

fn latest_ytdlp_sha() -> Result<String, String> {
    let agent = crate::net::internet_agent(Duration::from_secs(10), Duration::from_secs(20));
    let text = agent
        .get(&format!("{YTDLP_RELEASE}/{YTDLP_SUMS}"))
        .set("User-Agent", "Katydid-Sidecar/0.2")
        .call()
        .map_err(|e| format!("yt-dlp checksums: {e}"))?
        .into_string()
        .map_err(|e| format!("yt-dlp checksums: {e}"))?;
    downloader::parse_checksum_file(&text, ytdlp_asset()).ok_or_else(|| "yt-dlp checksums: asset not listed".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_is_pinned_and_stays_in_the_data_folder() {
        let m = manifest();
        assert!(!m.files.is_empty());
        for f in &m.files {
            assert!(downloader::is_sha256_hex(&f.sha256), "{}", f.url);
            assert!(f.url.starts_with("https://github.com/") || f.url.starts_with("https://huggingface.co/"), "{}", f.url);
            assert!(!f.url.contains("/main/") && !f.url.contains("/latest/"), "{}", f.url);
            for p in [&f.path, &f.extract_to, &f.check] {
                assert!(!p.starts_with('/') && !p.contains(".."), "{p}");
            }
            assert!(f.size_bytes > 0 && !f.license.is_empty(), "{}", f.url);
        }
    }

    #[test]
    fn the_voice_is_one_model_for_every_language() {
        for role in ["voice", "voice-codec"] {
            assert_eq!(manifest().files.iter().filter(|f| f.role == role).count(), 1, "{role}");
        }
        assert_eq!((listeners(true).len(), listeners(false).len()), (3, 2));
        assert!(target_supported("it"));
        assert!(!target_supported("ja"));
    }
}
