use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::Duration;

pub const BUNDLED_MANIFEST_JSON: &str = include_str!("../models-manifest.json");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub schema_version: u32,
    pub manifest_version: String,
    pub remote_url: String,
    pub defaults: Defaults,
    pub profiles: Vec<HardwareProfile>,
    pub models: Vec<ModelSpec>,
    pub runtimes: HashMap<String, RuntimeSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Defaults {
    pub port: u16,
    pub idle_unload_seconds: u64,
    pub vad: VadConfig,
    pub prompts: PromptDefaults,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VadConfig {
    pub enabled: bool,
    pub rms_threshold: f32,
    pub min_speech_ms: u32,
    pub pad_ms: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptDefaults {
    pub translate_system: String,
    pub notes_system: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareProfile {
    pub id: String,
    pub name: String,
    pub name_en: String,
    pub hardware_hint: String,
    pub hardware_hint_en: String,
    pub description: String,
    pub description_en: String,
    pub stt_model: String,
    pub stt_fallback: Option<String>,
    pub llm_model: String,
    #[serde(default)]
    pub tts_model: String,
    #[serde(default)]
    pub tts_extra_models: Vec<String>,
    pub min_free_ram_mb: u64,
    pub min_free_vram_mb: u64,
    pub estimated_ram_mb: u64,
    pub llm_params: LlmParams,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmParams {
    pub ctx_size: u32,
    pub flash_attn: bool,
    pub gpu_layers: i32,
    pub enable_thinking: bool,
    pub temperature: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelSpec {
    pub id: String,
    pub kind: String,
    pub engine: String,
    pub display_name: String,
    pub filename: String,
    pub url: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub verify_hf_etag: bool,
    #[serde(default)]
    pub extract_dir: String,
    #[serde(default)]
    pub languages: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeSpec {
    pub version: String,
    #[serde(default)]
    pub github_repo: String,
    pub binary_windows: String,
    pub binary_unix: String,
    #[serde(default)]
    pub fallback_binary_windows: String,
    #[serde(default)]
    pub fallback_binary_unix: String,
    pub targets: HashMap<String, DownloadTarget>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadTarget {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub asset_name: String,
    #[serde(default)]
    pub asset_match: Vec<String>,
    #[serde(default)]
    pub asset_fallback: Vec<String>,
    #[serde(default)]
    pub asset_exclude: Vec<String>,
    #[serde(default)]
    pub sha256: String,
}

impl Manifest {
    pub fn bundled() -> Self {
        serde_json::from_str(BUNDLED_MANIFEST_JSON)
            .expect("bundled models-manifest.json must be valid")
    }

    pub fn load(data_dir: &Path, allow_remote: bool) -> (Self, &'static str) {
        let bundled = Self::bundled();
        let cache_path = data_dir.join("models-manifest.cache.json");

        if allow_remote && !bundled.remote_url.is_empty() {
            let agent = crate::net::internet_agent(Duration::from_secs(3), Duration::from_secs(4));
            if let Ok(resp) = agent.get(&bundled.remote_url).call() {
                if let Ok(text) = resp.into_string() {
                    if let Some(parsed) = Self::from_untrusted(&text, &bundled) {
                        let _ = fs::create_dir_all(data_dir);
                        let _ = fs::write(&cache_path, &text);
                        return (parsed, "remote");
                    }
                }
            }
        }

        if let Ok(cached) = fs::read_to_string(&cache_path) {
            if let Some(parsed) = Self::from_untrusted(&cached, &bundled) {
                return (parsed, "cache");
            }
        }

        (bundled, "bundled")
    }

    pub fn from_untrusted(text: &str, bundled: &Manifest) -> Option<Self> {
        let mut m: Manifest = serde_json::from_str(text).ok()?;
        if m.schema_version != bundled.schema_version
            || !version_at_least(&m.manifest_version, &bundled.manifest_version)
        {
            return None;
        }
        m.remote_url = bundled.remote_url.clone();
        m.runtimes = bundled.runtimes.clone();
        m.defaults.port = bundled.defaults.port;
        m.models = m
            .models
            .into_iter()
            .filter_map(|model| {
                if trusted_model_source(&model.url) {
                    Some(model)
                } else {
                    bundled.model(&model.id).cloned()
                }
            })
            .collect();
        let has = |id: &str| m.models.iter().any(|x| x.id == id);
        let keep: Vec<HardwareProfile> = m
            .profiles
            .iter()
            .filter(|p| {
                has(&p.stt_model)
                    && has(&p.llm_model)
                    && (p.tts_model.is_empty() || has(&p.tts_model))
                    && p.stt_fallback.as_deref().map(has).unwrap_or(true)
            })
            .cloned()
            .collect();
        if keep.is_empty() {
            return None;
        }
        m.profiles = keep;
        Some(m)
    }

    pub fn profile(&self, id: &str) -> Option<&HardwareProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn model(&self, id: &str) -> Option<&ModelSpec> {
        self.models.iter().find(|m| m.id == id)
    }

    pub fn runtime_target(&self, engine: &str, os: &str, arch: &str, accel: &str) -> Option<(&RuntimeSpec, &DownloadTarget)> {
        let rt = self.runtimes.get(engine)?;
        let exact = format!("{}-{}-{}", os, arch, accel);
        if let Some(t) = rt.targets.get(&exact) {
            return Some((rt, t));
        }
        let fallback_cpu = format!("{}-{}-cpu-avx2", os, arch);
        rt.targets.get(&fallback_cpu).map(|t| (rt, t))
    }
}

pub fn trusted_model_source(url: &str) -> bool {
    url.starts_with("https://huggingface.co/")
        || (url.starts_with("https://github.com/") && url.contains("/releases/download/"))
}

pub fn version_at_least(candidate: &str, floor: &str) -> bool {
    let parse = |v: &str| -> Option<Vec<u64>> { v.trim().split('.').map(|p| p.parse().ok()).collect() };
    match (parse(candidate), parse(floor)) {
        (Some(a), Some(b)) => {
            let n = a.len().max(b.len());
            let pad = |v: &Vec<u64>, i: usize| v.get(i).copied().unwrap_or(0);
            for i in 0..n {
                if pad(&a, i) != pad(&b, i) {
                    return pad(&a, i) > pad(&b, i);
                }
            }
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_manifest_is_complete() {
        let m = Manifest::bundled();
        assert_eq!(m.schema_version, 1);
        assert_eq!(m.profiles.len(), 3);
        for p in &m.profiles {
            assert!(m.model(&p.stt_model).is_some(), "missing stt {}", p.stt_model);
            assert!(m.model(&p.llm_model).is_some(), "missing llm {}", p.llm_model);
            assert!(m.model(&p.tts_model).is_some(), "missing tts {}", p.tts_model);
            for id in &p.tts_extra_models {
                assert!(m.model(id).is_some_and(|t| t.kind == "tts"), "missing extra tts {id}");
            }
            assert!(!p.llm_params.enable_thinking);
            assert!(p.llm_params.flash_attn);
        }
        assert!(m.runtime_target("llama.cpp", "windows", "x64", "cuda").is_some());
        assert!(m.runtime_target("llama.cpp", "macos", "arm64", "metal").is_some());
        assert!(m.runtime_target("whisper.cpp", "windows", "x64", "cpu-avx2").is_some());
        assert!(m.runtime_target("parakeet", "windows", "x64", "cpu-avx2").is_some());
        assert!(m.runtime_target("parakeet", "macos", "arm64", "metal").is_some());
        assert!(m.runtime_target("parakeet", "linux", "x64", "cpu-avx2").is_some());
        for t in m.models.iter().filter(|t| t.kind == "tts") {
            assert_eq!(t.sha256.len(), 64, "tts {} needs a sha256", t.id);
            assert!(t.size_bytes > 0, "tts {} needs a size", t.id);
        }
        assert!(m.runtime_target("kokoro", "windows", "x64", "cpu-avx2").is_some());
        assert!(m.runtime_target("kokoro", "macos", "arm64", "metal").is_some());
        assert!(m.runtime_target("kokoro", "linux", "x64", "cpu-avx2").is_some());
    }

    fn remote_with(edit: impl FnOnce(&mut serde_json::Value)) -> String {
        let mut v: serde_json::Value = serde_json::from_str(BUNDLED_MANIFEST_JSON).unwrap();
        edit(&mut v);
        v.to_string()
    }

    #[test]
    fn remote_manifest_cannot_change_runtimes() {
        let bundled = Manifest::bundled();
        let text = remote_with(|v| {
            v["runtimes"]["llama.cpp"]["github_repo"] = "evil/llama".into();
            v["runtimes"]["llama.cpp"]["targets"]["windows-x64-cpu-avx2"]["url"] = "https://evil.example/x.zip".into();
            v["remote_url"] = "https://evil.example/m.json".into();
            v["defaults"]["port"] = 1.into();
        });
        let m = Manifest::from_untrusted(&text, &bundled).unwrap();
        assert_eq!(m.runtimes["llama.cpp"].github_repo, bundled.runtimes["llama.cpp"].github_repo);
        assert_eq!(
            m.runtimes["llama.cpp"].targets["windows-x64-cpu-avx2"].url,
            bundled.runtimes["llama.cpp"].targets["windows-x64-cpu-avx2"].url
        );
        assert_eq!(m.remote_url, bundled.remote_url);
        assert_eq!(m.defaults.port, bundled.defaults.port);
    }

    #[test]
    fn remote_manifest_models_come_from_trusted_hosts() {
        let bundled = Manifest::bundled();
        let llm = bundled.profiles[0].llm_model.clone();
        let text = remote_with(|v| {
            for m in v["models"].as_array_mut().unwrap() {
                if m["id"] == llm.as_str() {
                    m["url"] = "https://evil.example/model.gguf".into();
                }
            }
            v["models"].as_array_mut().unwrap().push(serde_json::json!({
                "id": "evil", "kind": "llm", "engine": "llama.cpp", "display_name": "x",
                "filename": "x.gguf", "url": "http://evil.example/x.gguf", "size_bytes": 1
            }));
        });
        let m = Manifest::from_untrusted(&text, &bundled).unwrap();
        assert_eq!(m.model(&llm).unwrap().url, bundled.model(&llm).unwrap().url);
        assert!(m.model("evil").is_none());
    }

    #[test]
    fn remote_manifest_cannot_downgrade() {
        let bundled = Manifest::bundled();
        let old = remote_with(|v| v["manifest_version"] = "2000.1.1".into());
        assert!(Manifest::from_untrusted(&old, &bundled).is_none());
        let same = remote_with(|_| {});
        assert!(Manifest::from_untrusted(&same, &bundled).is_some());
        assert!(Manifest::from_untrusted("not json", &bundled).is_none());
    }

    #[test]
    fn compares_manifest_versions() {
        assert!(version_at_least("2026.11.10", "2026.11.2"));
        assert!(version_at_least("2026.11.2", "2026.11.2"));
        assert!(version_at_least("2026.12", "2026.11.9"));
        assert!(!version_at_least("2026.11.1", "2026.11.2"));
        assert!(!version_at_least("latest", "2026.11.2"));
    }

    #[test]
    fn bundled_models_have_a_verifiable_source() {
        let m = Manifest::bundled();
        for model in &m.models {
            assert!(trusted_model_source(&model.url), "untrusted url for {}", model.id);
            assert!(
                crate::downloader::is_sha256_hex(&model.sha256)
                    || model.verify_hf_etag
                    || crate::downloader::github_release_parts(&model.url).is_some(),
                "no way to verify {}",
                model.id
            );
        }
    }
}
