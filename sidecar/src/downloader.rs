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
    #[serde(skip)]
    pub cancelled: bool,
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
            cancelled: false,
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
    if !is_sha256_hex(expected_sha256) && !verify_hf_etag && github_release_parts(url).is_none() {
        return Err(format!("No SHA-256 pinned for {label}: refusing an unverified download"));
    }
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

    let agent = crate::net::internet_agent(Duration::from_secs(15), Duration::from_secs(60));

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

    let pinned = is_sha256_hex(expected_sha256).then(|| expected_sha256.to_lowercase());
    let check_hash = match pinned {
        Some(h) => h,
        None => {
            let from_etag = if verify_hf_etag {
                huggingface_sha256(url)
            } else {
                None
            };
            from_etag
                .or_else(|| github_release_digest_for_url(url))
                .ok_or_else(|| format!("No SHA-256 available for {label}: refusing an unverified download"))?
        }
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
            if p.cancelled {
                return Err(format!("download {label} stopped"));
            }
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

    {
        let mut p = progress.lock().unwrap();
        p.stage = "verifying".to_string();
    }
    let actual = sha256_file(&part_path).map_err(|e| format!("sha256 failed: {e}"))?;
    if !actual.eq_ignore_ascii_case(&check_hash) {
        let _ = fs::remove_file(&part_path);
        return Err(format!(
            "SHA-256 mismatch for {label}: expected {check_hash}, got {actual}"
        ));
    }

    fs::rename(&part_path, dest).map_err(|e| format!("finalize file failed: {e}"))?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedAsset {
    pub name: String,
    pub url: String,
    pub sha256: Option<String>,
}

fn github_agent() -> ureq::Agent {
    crate::net::internet_agent(Duration::from_secs(10), Duration::from_secs(15))
}

fn github_json(url: &str) -> Result<Value, String> {
    github_agent()
        .get(url)
        .set("User-Agent", "Katydid-Sidecar/0.2")
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("GitHub lookup failed ({url}): {e}"))?
        .into_json()
        .map_err(|e| format!("Invalid GitHub JSON ({url}): {e}"))
}

pub fn release_api_url(repo: &str, version: &str) -> String {
    let v = version.trim();
    if v.is_empty() || v.eq_ignore_ascii_case("latest") {
        format!("https://api.github.com/repos/{repo}/releases/latest")
    } else {
        format!("https://api.github.com/repos/{repo}/releases/tags/{v}")
    }
}

pub fn resolve_github_asset(
    repo: &str,
    version: &str,
    asset_name: &str,
    match_tokens: &[String],
    fallback_tokens: &[String],
) -> Result<ResolvedAsset, String> {
    let body = github_json(&release_api_url(repo, version))?;
    let assets = body
        .get("assets")
        .and_then(|a| a.as_array())
        .ok_or_else(|| format!("No release assets found in {repo}"))?;
    let (name, url) = if asset_name.is_empty() {
        pick_github_asset(assets, match_tokens, fallback_tokens)
            .ok_or_else(|| format!("No matching release asset in {repo} for {match_tokens:?}"))?
    } else {
        find_asset(assets, asset_name)
            .ok_or_else(|| format!("Release asset {asset_name} not found in {repo} {version}"))?
    };
    let sha256 = asset_digest(assets, &name).or_else(|| checksum_from_release_files(assets, &name));
    Ok(ResolvedAsset { name, url, sha256 })
}

pub fn expected_runtime_sha(pinned: &str, published: Option<&str>, name: &str) -> Result<String, String> {
    let pinned = is_sha256_hex(pinned).then(|| pinned.to_lowercase());
    let published = published.filter(|h| is_sha256_hex(h)).map(str::to_lowercase);
    match (pinned, published) {
        (Some(p), Some(g)) if p != g => Err(format!(
            "SHA-256 of {name} does not match: manifest {p}, release {g}"
        )),
        (Some(p), _) => Ok(p),
        (None, Some(g)) => Ok(g),
        (None, None) => Err(format!(
            "{name} has no published SHA-256 and none is pinned: refusing to install it"
        )),
    }
}

fn find_asset(assets: &[Value], name: &str) -> Option<(String, String)> {
    assets.iter().find_map(|a| {
        let n = a.get("name")?.as_str()?;
        let dl = a.get("browser_download_url")?.as_str()?;
        (n == name).then(|| (n.to_string(), dl.to_string()))
    })
}

pub fn asset_digest(assets: &[Value], name: &str) -> Option<String> {
    assets
        .iter()
        .find(|a| a.get("name").and_then(|v| v.as_str()) == Some(name))
        .and_then(|a| a.get("digest"))
        .and_then(|d| d.as_str())
        .and_then(|d| d.strip_prefix("sha256:"))
        .map(|h| h.to_lowercase())
        .filter(|h| is_sha256_hex(h))
}

fn checksum_from_release_files(assets: &[Value], name: &str) -> Option<String> {
    let lower = name.to_lowercase();
    let candidates: Vec<&str> = assets
        .iter()
        .filter_map(|a| a.get("name").and_then(|v| v.as_str()))
        .filter(|n| {
            let l = n.to_lowercase();
            l == format!("{lower}.sha256")
                || l == format!("{lower}.sha256sum")
                || l == "sha256sums"
                || l == "sha256sums.txt"
                || l == "checksums.txt"
        })
        .collect();
    for c in candidates {
        let (_, url) = find_asset(assets, c)?;
        let text = github_agent()
            .get(&url)
            .set("User-Agent", "Katydid-Sidecar/0.2")
            .call()
            .ok()?
            .into_string()
            .ok()?;
        if let Some(h) = parse_checksum_file(&text, name) {
            return Some(h);
        }
    }
    None
}

pub fn parse_checksum_file(text: &str, name: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    for line in &lines {
        let mut parts = line.split_whitespace();
        let (Some(hash), file) = (parts.next(), parts.next()) else {
            continue;
        };
        let hash = hash.to_lowercase();
        if !is_sha256_hex(&hash) {
            continue;
        }
        match file {
            Some(f) if f.trim_start_matches('*') == name => return Some(hash),
            None if lines.len() == 1 => return Some(hash),
            _ => {}
        }
    }
    None
}

fn huggingface_sha256(url: &str) -> Option<String> {
    const HOST: &str = "https://huggingface.co";
    let agent = crate::net::no_redirect_agent(Duration::from_secs(15), Duration::from_secs(30));
    let mut next = url.to_string();
    for _ in 0..5 {
        if !next.starts_with(&format!("{HOST}/")) {
            return None;
        }
        let resp = agent.head(&next).set("User-Agent", "Katydid-Sidecar/0.1").call().ok()?;
        if let Some(sha) = resp.header("X-Linked-Etag").map(etag_sha256).filter(|s| is_sha256_hex(s)) {
            return Some(sha);
        }
        let location = resp.header("Location")?;
        next = if location.starts_with('/') { format!("{HOST}{location}") } else { location.to_string() };
    }
    None
}

pub fn etag_sha256(raw: &str) -> String {
    raw.trim()
        .trim_start_matches("W/")
        .trim_matches('"')
        .to_lowercase()
}

pub fn github_release_parts(url: &str) -> Option<(String, String, String)> {
    let rest = url.strip_prefix("https://github.com/")?;
    let mut it = rest.splitn(6, '/');
    let owner = it.next()?;
    let repo = it.next()?;
    if it.next()? != "releases" || it.next()? != "download" {
        return None;
    }
    let tag = it.next()?;
    let name = it.next()?;
    if owner.is_empty() || repo.is_empty() || tag.is_empty() || name.is_empty() || name.contains('/') {
        return None;
    }
    Some((format!("{owner}/{repo}"), tag.to_string(), name.to_string()))
}

fn github_release_digest_for_url(url: &str) -> Option<String> {
    let (repo, tag, name) = github_release_parts(url)?;
    let body = github_json(&release_api_url(&repo, &tag)).ok()?;
    let assets = body.get("assets")?.as_array()?;
    asset_digest(assets, &name).or_else(|| checksum_from_release_files(assets, &name))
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
    fn reads_release_digests_and_checksum_files() {
        let hash = "a".repeat(64);
        let assets = vec![
            serde_json::json!({ "name": "rt.zip", "browser_download_url": "https://x/rt.zip", "digest": format!("sha256:{}", hash.to_uppercase()) }),
            serde_json::json!({ "name": "other.zip", "browser_download_url": "https://x/o.zip", "digest": null }),
        ];
        assert_eq!(asset_digest(&assets, "rt.zip"), Some(hash.clone()));
        assert_eq!(asset_digest(&assets, "other.zip"), None);
        assert_eq!(asset_digest(&assets, "missing.zip"), None);

        let sums = format!("{hash}  rt.zip\n{}  *other.zip\n", "b".repeat(64));
        assert_eq!(parse_checksum_file(&sums, "rt.zip"), Some(hash.clone()));
        assert_eq!(parse_checksum_file(&sums, "other.zip"), Some("b".repeat(64)));
        assert_eq!(parse_checksum_file(&sums, "nope.zip"), None);
        assert_eq!(parse_checksum_file(&format!("{hash}\n"), "rt.zip"), Some(hash.clone()));
        assert_eq!(parse_checksum_file("not a hash rt.zip", "rt.zip"), None);
        assert_eq!(etag_sha256(&format!("W/\"{}\"", hash.to_uppercase())), hash);
    }

    #[test]
    #[ignore]
    fn huggingface_models_publish_a_sha256() {
        for m in crate::manifest::Manifest::bundled().models {
            if m.url.starts_with("https://huggingface.co/") {
                let sha = huggingface_sha256(&m.url);
                assert!(sha.is_some(), "{}", m.id);
                if m.id == "ministral-3-3b-q4_k_m" {
                    assert_eq!(sha.as_deref(), Some("fec9d28c7f8dab7c6857d54b56c8264cce57d6f6d9003bd4110f6457f071c65a"));
                }
            }
        }
    }

    #[test]
    fn runtime_hash_must_be_known_and_agree() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        assert_eq!(expected_runtime_sha(&a, None, "x"), Ok(a.clone()));
        assert_eq!(expected_runtime_sha("", Some(&b), "x"), Ok(b.clone()));
        assert_eq!(expected_runtime_sha(&a.to_uppercase(), Some(&a), "x"), Ok(a.clone()));
        assert!(expected_runtime_sha(&a, Some(&b), "x").is_err());
        assert!(expected_runtime_sha("", None, "x").is_err());
        assert!(expected_runtime_sha("", Some("short"), "x").is_err());
    }

    #[test]
    fn parses_github_release_download_urls() {
        assert_eq!(
            github_release_parts("https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/model.tar.bz2"),
            Some(("k2-fsa/sherpa-onnx".into(), "asr-models".into(), "model.tar.bz2".into()))
        );
        assert_eq!(github_release_parts("https://huggingface.co/a/b/resolve/main/x.gguf"), None);
        assert_eq!(github_release_parts("https://github.com/a/b/archive/main.zip"), None);
        assert_eq!(release_api_url("a/b", "latest"), "https://api.github.com/repos/a/b/releases/latest");
        assert_eq!(release_api_url("a/b", "v1.2.3"), "https://api.github.com/repos/a/b/releases/tags/v1.2.3");
    }

    #[test]
    fn refuses_downloads_without_a_hash() {
        let dir = std::env::temp_dir().join(format!("katydid-nohash-{}", std::process::id()));
        let progress = Arc::new(Mutex::new(DownloadProgress::default()));
        let err = download_file(
            "https://example.com/bin.zip",
            &dir.join("bin.zip"),
            "",
            false,
            0,
            "runtime",
            &progress,
        );
        assert!(err.unwrap_err().contains("refusing"));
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
    fn nvidia_gets_the_engine_that_needs_no_cuda_files() {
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
        assert_eq!(hit.map(|(n, _)| n).as_deref(), Some("llama-b9000-bin-win-vulkan-x64.zip"));
    }
}
