use crate::hardware::{self, HardwareInfo, MemoryGuardResult};
use crate::manifest::{HardwareProfile, Manifest, ModelSpec};
use crate::tts::SpeechJob;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fs;
use std::io::Read;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn chat_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout_read(Duration::from_secs(900))
            .build()
    })
}

fn stt_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout_read(Duration::from_secs(30))
            .build()
    })
}

pub struct WorkerProcess {
    pub child: Child,
    pub port: u16,
    pub model_id: String,
}

pub enum SttBackend {
    WhisperServer(WorkerProcess),
    WhisperCli {
        binary: PathBuf,
        model: PathBuf,
        model_id: String,
        threads: usize,
    },
    Parakeet {
        binary: PathBuf,
        encoder: PathBuf,
        decoder: PathBuf,
        joiner: PathBuf,
        tokens: PathBuf,
        model_id: String,
        threads: usize,
    },
}

pub struct ChatJob {
    port: u16,
    body: Value,
}

impl ChatJob {
    fn send(self) -> Result<ureq::Response, (u16, String)> {
        let url = format!("http://127.0.0.1:{}/v1/chat/completions", self.port);
        chat_agent()
            .post(&url)
            .set("Content-Type", "application/json")
            .send_json(self.body)
            .map_err(|e| (502, format!("Errore llama-server: {e}")))
    }

    pub fn run(self) -> Result<Value, (u16, String)> {
        self.send()?
            .into_json::<Value>()
            .map_err(|e| (502, format!("Risposta JSON non valida da llama-server: {e}")))
    }

    pub fn run_stream(self) -> Result<Box<dyn Read + Send>, (u16, String)> {
        Ok(self.send()?.into_reader())
    }
}

pub enum SttCall {
    WhisperServer {
        port: u16,
    },
    WhisperCli {
        binary: PathBuf,
        model: PathBuf,
        threads: usize,
    },
    Parakeet {
        binary: PathBuf,
        encoder: PathBuf,
        decoder: PathBuf,
        joiner: PathBuf,
        tokens: PathBuf,
        threads: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SttPriority {
    Final,
    Draft,
}

#[derive(Default)]
struct SttQueueState {
    busy: bool,
    seq: u64,
    waiting_finals: VecDeque<u64>,
    waiting_draft: Option<u64>,
}

pub struct SttQueue {
    state: Mutex<SttQueueState>,
    cvar: Condvar,
}

struct BusyGuard<'a> {
    q: &'a SttQueue,
}

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        let mut s = self.q.state.lock().unwrap_or_else(|e| e.into_inner());
        s.busy = false;
        self.q.cvar.notify_all();
    }
}

impl SttQueue {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(SttQueueState::default()),
            cvar: Condvar::new(),
        }
    }

    #[cfg(test)]
    pub fn run<T>(&self, max_wait: Duration, work: impl FnOnce() -> Result<T, (u16, String)>) -> Result<T, (u16, String)> {
        self.run_prioritized(SttPriority::Final, max_wait, work)
    }

    pub fn run_prioritized<T>(
        &self,
        priority: SttPriority,
        max_wait: Duration,
        work: impl FnOnce() -> Result<T, (u16, String)>,
    ) -> Result<T, (u16, String)> {
        let deadline = Instant::now() + max_wait;
        let _guard = {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if priority == SttPriority::Draft && !s.waiting_finals.is_empty() {
                return Err((503, "Trascrizione finale prioritaria in attesa.".into()));
            }
            s.seq = s.seq.wrapping_add(1);
            let id = s.seq;
            match priority {
                SttPriority::Final => {
                    s.waiting_finals.push_back(id);
                    if s.waiting_draft.is_some() {
                        s.waiting_draft = None;
                    }
                    self.cvar.notify_all();
                    loop {
                        if !s.busy && s.waiting_finals.front() == Some(&id) {
                            s.waiting_finals.pop_front();
                            s.busy = true;
                            break BusyGuard { q: self };
                        }
                        let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                            s.waiting_finals.retain(|&x| x != id);
                            self.cvar.notify_all();
                            return Err((503, "Trascrizione in ritardo: segmento scartato.".into()));
                        };
                        let (next, res) = self.cvar.wait_timeout(s, rem).unwrap_or_else(|e| e.into_inner());
                        s = next;
                        if res.timed_out() && !(!s.busy && s.waiting_finals.front() == Some(&id)) {
                            s.waiting_finals.retain(|&x| x != id);
                            self.cvar.notify_all();
                            return Err((503, "Trascrizione in ritardo: segmento scartato.".into()));
                        }
                    }
                }
                SttPriority::Draft => {
                    s.waiting_draft = Some(id);
                    self.cvar.notify_all();
                    loop {
                        if s.waiting_draft != Some(id) || !s.waiting_finals.is_empty() {
                            if s.waiting_draft == Some(id) {
                                s.waiting_draft = None;
                            }
                            return Err((503, "Draft superato.".into()));
                        }
                        if !s.busy {
                            s.waiting_draft = None;
                            s.busy = true;
                            break BusyGuard { q: self };
                        }
                        let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                            if s.waiting_draft == Some(id) {
                                s.waiting_draft = None;
                            }
                            return Err((503, "Trascrizione in ritardo: draft scartato.".into()));
                        };
                        let (next, res) = self.cvar.wait_timeout(s, rem).unwrap_or_else(|e| e.into_inner());
                        s = next;
                        if res.timed_out() && (s.busy || s.waiting_draft != Some(id) || !s.waiting_finals.is_empty()) {
                            if s.waiting_draft == Some(id) {
                                s.waiting_draft = None;
                            }
                            return Err((503, "Trascrizione in ritardo: draft scartato.".into()));
                        }
                    }
                }
            }
        };
        work()
    }
}

impl SttCall {
    pub fn parakeet_model(&self) -> Option<crate::stt::ParakeetModel> {
        let SttCall::Parakeet { binary, encoder, decoder, joiner, tokens, threads } = self else {
            return None;
        };
        Some(crate::stt::ParakeetModel {
            library: runtime_library_near(binary, crate::tts::C_API_LIBRARY)?,
            encoder: encoder.clone(),
            decoder: decoder.clone(),
            joiner: joiner.clone(),
            tokens: tokens.clone(),
            threads: *threads,
        })
    }

    pub fn run(&self, speech_wav: &[u8], language: Option<&str>) -> Result<Value, (u16, String)> {
        self.run_audio(Some(speech_wav), None, language)
    }

    pub fn run_pcm(&self, sample_rate: u32, samples: &[i16], raw_wav: Option<&[u8]>, language: Option<&str>) -> Result<Value, (u16, String)> {
        self.run_audio(raw_wav, Some((sample_rate, samples)), language)
    }

    fn run_audio(&self, raw_wav: Option<&[u8]>, pcm: Option<(u32, &[i16])>, language: Option<&str>) -> Result<Value, (u16, String)> {
        let hint = language.filter(|l| !l.is_empty() && *l != "auto");
        match self {
            SttCall::WhisperServer { port } => {
                let owned_wav;
                let speech_wav = match (raw_wav, pcm) {
                    (Some(w), _) => w,
                    (None, Some((rate, s))) => {
                        owned_wav = crate::vad::encode_mono_pcm16_wav(s, rate);
                        &owned_wav
                    }
                    (None, None) => return Err((400, "Nessun file audio ricevuto".into())),
                };
                let boundary = "----KatydidAudioBoundary948271";
                let mut payload = Vec::with_capacity(speech_wav.len() + 640);
                payload.extend_from_slice(
                    format!(
                        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
                    )
                    .as_bytes(),
                );
                payload.extend_from_slice(speech_wav);
                payload.extend_from_slice(b"\r\n");
                let response_format = if hint.is_some() { "json" } else { "verbose_json" };
                payload.extend_from_slice(
                    format!("--{boundary}\r\nContent-Disposition: form-data; name=\"response_format\"\r\n\r\n{response_format}\r\n")
                        .as_bytes(),
                );
                payload.extend_from_slice(
                    format!("--{boundary}\r\nContent-Disposition: form-data; name=\"no_timestamps\"\r\n\r\ntrue\r\n")
                        .as_bytes(),
                );
                payload.extend_from_slice(
                    format!("--{boundary}\r\nContent-Disposition: form-data; name=\"temperature\"\r\n\r\n0.0\r\n")
                        .as_bytes(),
                );
                if let Some(lang) = hint {
                    let short = lang.split('-').next().unwrap_or(lang);
                    payload.extend_from_slice(
                        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\n{short}\r\n")
                            .as_bytes(),
                    );
                }
                payload.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

                let url = format!("http://127.0.0.1:{}/inference", port);
                let resp = stt_agent()
                    .post(&url)
                    .set("Content-Type", &format!("multipart/form-data; boundary={boundary}"))
                    .send_bytes(&payload)
                    .map_err(|e| (502, format!("Errore whisper-server: {e}")))?;

                let raw: Value = resp
                    .into_json()
                    .map_err(|e| (502, format!("Risposta JSON non valida da whisper-server: {e}")))?;
                let text = raw
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let detected = raw
                    .get("language")
                    .or_else(|| raw.get("detected_language"))
                    .and_then(|v| v.as_str())
                    .or(language)
                    .unwrap_or("")
                    .to_string();
                Ok(json!({ "text": text, "language": detected }))
            }
            SttCall::WhisperCli {
                binary,
                model,
                threads,
            } => {
                let owned_wav;
                let speech_wav = match (raw_wav, pcm) {
                    (Some(w), _) => w,
                    (None, Some((rate, s))) => {
                        owned_wav = crate::vad::encode_mono_pcm16_wav(s, rate);
                        &owned_wav
                    }
                    (None, None) => return Err((400, "Nessun file audio ricevuto".into())),
                };
                let wav_path = write_temp_wav(speech_wav).map_err(|e| (500, e))?;
                let mut cmd = Command::new(binary);
                cmd.arg("-m")
                    .arg(model)
                    .arg("-f")
                    .arg(&wav_path)
                    .arg("-nt")
                    .arg("-np")
                    .arg("-bs")
                    .arg("1")
                    .arg("-bo")
                    .arg("1")
                    .arg("-t")
                    .arg(threads.to_string());
                if let Some(lang) = hint {
                    let short = lang.split('-').next().unwrap_or(lang);
                    cmd.arg("-l").arg(short);
                }
                hide_window(&mut cmd);
                let out = cmd.output();
                let _ = fs::remove_file(&wav_path);
                let out = out.map_err(|e| (502, format!("Errore whisper-cli: {e}")))?;
                if !out.status.success() {
                    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    return Err((502, format!("whisper-cli fallito: {err}")));
                }
                let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                Ok(json!({ "text": text, "language": language.unwrap_or("") }))
            }
            SttCall::Parakeet {
                binary,
                encoder,
                decoder,
                joiner,
                tokens,
                threads,
            } => {
                if let Some(model) = self.parakeet_model() {
                    let direct = pcm.map(|(rate, s)| (rate, crate::vad::pcm16_to_f32(s)));
                    let decoded = if direct.is_some() {
                        direct
                    } else {
                        raw_wav.and_then(crate::vad::mono_samples)
                    };
                    if let Some((rate, samples)) = decoded {
                        match crate::stt::transcribe(&model, &samples, rate) {
                            Ok(text) => return Ok(json!({ "text": text, "language": language.unwrap_or("") })),
                            Err(e) => eprintln!("katydid-sidecar: persistent Parakeet worker unavailable ({e}), using sherpa-onnx-offline"),
                        }
                    }
                }
                let owned_wav;
                let speech_wav = match (raw_wav, pcm) {
                    (Some(w), _) => w,
                    (None, Some((rate, s))) => {
                        owned_wav = crate::vad::encode_mono_pcm16_wav(s, rate);
                        &owned_wav
                    }
                    (None, None) => return Err((400, "Nessun file audio ricevuto".into())),
                };
                let wav_path = write_temp_wav(speech_wav).map_err(|e| (500, e))?;
                let mut cmd = Command::new(binary);
                cmd.arg(format!("--tokens={}", tokens.display()))
                    .arg(format!("--encoder={}", encoder.display()))
                    .arg(format!("--decoder={}", decoder.display()))
                    .arg(format!("--joiner={}", joiner.display()))
                    .arg("--model-type=nemo_transducer")
                    .arg(format!("--num-threads={threads}"))
                    .arg(&wav_path);
                hide_window(&mut cmd);
                let out = cmd.output();
                let _ = fs::remove_file(&wav_path);
                let out = out.map_err(|e| (502, format!("Errore sherpa-onnx-offline: {e}")))?;
                if !out.status.success() {
                    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    return Err((502, format!("sherpa-onnx-offline fallito: {err}")));
                }
                let stdout = String::from_utf8_lossy(&out.stdout);
                let stderr = String::from_utf8_lossy(&out.stderr);
                let text = parse_parakeet_output(&stdout, &stderr);
                Ok(json!({ "text": text, "language": language.unwrap_or("") }))
            }
        }
    }
}

impl SttBackend {
    pub fn model_id(&self) -> &str {
        match self {
            SttBackend::WhisperServer(w) => &w.model_id,
            SttBackend::WhisperCli { model_id, .. } => model_id,
            SttBackend::Parakeet { model_id, .. } => model_id,
        }
    }

    pub fn call(&self) -> SttCall {
        match self {
            SttBackend::WhisperServer(w) => SttCall::WhisperServer { port: w.port },
            SttBackend::WhisperCli { binary, model, threads, .. } => SttCall::WhisperCli {
                binary: binary.clone(),
                model: model.clone(),
                threads: *threads,
            },
            SttBackend::Parakeet { binary, encoder, decoder, joiner, tokens, threads, .. } => SttCall::Parakeet {
                binary: binary.clone(),
                encoder: encoder.clone(),
                decoder: decoder.clone(),
                joiner: joiner.clone(),
                tokens: tokens.clone(),
                threads: *threads,
            },
        }
    }

    pub fn kill(&mut self) {
        if let SttBackend::WhisperServer(w) = self {
            let _ = w.child.kill();
            let _ = w.child.wait();
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TtsFamily {
    #[default]
    Kokoro,
    Vits,
}

#[derive(Clone, Debug)]
pub struct TtsBackend {
    pub family: TtsFamily,
    pub binary: PathBuf,
    pub library: Option<PathBuf>,
    pub model: PathBuf,
    pub voices: PathBuf,
    pub tokens: PathBuf,
    pub data_dir: PathBuf,
    pub dict_dir: Option<PathBuf>,
    pub lexicons: Vec<PathBuf>,
    pub model_id: String,
    pub threads: usize,
}

const GPU_ENGINE: &str = if cfg!(target_os = "windows") { "ggml-vulkan.dll" } else { "libggml-vulkan.so" };
const SPARE_VRAM_MB: std::ops::RangeInclusive<u64> = 192..=1024;

pub fn uses_gpu(binary: &Path, hw: &HardwareInfo) -> bool {
    hardware::has_gpu(hw) && (hw.accelerator == "metal" || binary.with_file_name(GPU_ENGINE).is_file())
}

pub fn llama_device_args(gpu: bool, hw: &HardwareInfo) -> Vec<String> {
    if !gpu {
        return ["-ngl", "0", "-dev", "none"].map(String::from).to_vec();
    }
    let spare = (hw.total_vram_mb / 10).clamp(*SPARE_VRAM_MB.start(), *SPARE_VRAM_MB.end());
    ["-ngl", "auto", "-fit", "on", "-fitt", &spare.to_string()].map(String::from).to_vec()
}

pub struct WorkerManager {
    pub data_dir: PathBuf,
    pub llm: Option<WorkerProcess>,
    pub stt: Option<SttBackend>,
    pub tts: Option<TtsBackend>,
    pub loaded_profile: Option<String>,
    pub loaded_request: Option<String>,
    pub last_guard: Option<MemoryGuardResult>,
    pub last_activity: Instant,
    pub llm_on_gpu: bool,
    pub gpu_failed: bool,
}

impl WorkerManager {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            llm: None,
            stt: None,
            tts: None,
            loaded_profile: None,
            loaded_request: None,
            last_guard: None,
            last_activity: Instant::now(),
            llm_on_gpu: false,
            gpu_failed: false,
        }
    }

    pub fn models_dir(&self) -> PathBuf {
        self.data_dir.join("models")
    }

    pub fn runtimes_dir(&self) -> PathBuf {
        self.data_dir.join("runtimes")
    }

    pub fn model_path(&self, model: &ModelSpec) -> PathBuf {
        self.models_dir().join(&model.filename)
    }

    pub fn model_installed(&self, model: &ModelSpec) -> bool {
        if !model.extract_dir.is_empty() {
            let dir = self.models_dir().join(&model.extract_dir);
            if model.kind == "tts" && model.engine == "vits" {
                return find_vits_files(&dir).is_some();
            }
            if model.kind == "tts" {
                return find_file_recursive(&dir, "model.onnx").is_some()
                    && find_file_recursive(&dir, "voices.bin").is_some()
                    && find_file_recursive(&dir, "tokens.txt").is_some();
            }
            return find_file_recursive(&dir, "tokens.txt").is_some()
                && find_file_matching(&dir, "encoder", ".onnx").is_some();
        }
        let p = self.model_path(model);
        p.exists() && p.metadata().map(|m| m.len() > 0).unwrap_or(false)
    }

    pub fn runtime_binary(&self, engine: &str, manifest: &Manifest) -> Option<(PathBuf, bool)> {
        let rt = manifest.runtimes.get(engine)?;
        let (primary, fallback) = if cfg!(target_os = "windows") {
            (&rt.binary_windows, &rt.fallback_binary_windows)
        } else {
            (&rt.binary_unix, &rt.fallback_binary_unix)
        };
        let bases = self.runtime_bases(engine, &rt.version);
        if engine == "llama.cpp" {
            let gpu = bases.iter().filter_map(|b| find_file_recursive(b, primary)).find(|p| p.with_file_name(GPU_ENGINE).is_file());
            if let Some(p) = gpu {
                return Some((p, false));
            }
        }
        for base in &bases {
            if let Some(p) = find_file_recursive(base, primary) {
                return Some((p, false));
            }
        }
        if !fallback.is_empty() {
            for base in &bases {
                if let Some(p) = find_file_recursive(base, fallback) {
                    return Some((p, true));
                }
            }
        }
        None
    }

    pub fn lacks_gpu_engine(&self, manifest: &Manifest, hw: &HardwareInfo) -> bool {
        matches!(hw.accelerator.as_str(), "cuda" | "vulkan")
            && self.runtime_binary("llama.cpp", manifest).is_some_and(|(binary, _)| !uses_gpu(&binary, hw))
    }

    pub fn drop_replaced_engine(&self, manifest: &Manifest) {
        let Some((binary, _)) = self.runtime_binary("llama.cpp", manifest) else { return };
        let Some(rt) = manifest.runtimes.get("llama.cpp") else { return };
        if !binary.with_file_name(GPU_ENGINE).is_file() || rt.version.is_empty() || rt.version == "latest" {
            return;
        }
        for base in self.runtime_bases("llama.cpp", &rt.version) {
            if !binary.starts_with(&base) {
                let _ = fs::remove_dir_all(base);
            }
        }
    }

    fn runtime_bases(&self, engine: &str, version: &str) -> Vec<PathBuf> {
        let mut roots = vec![self.runtimes_dir().join(engine)];
        if engine == "kokoro" {
            roots.push(self.runtimes_dir().join("parakeet"));
        } else if engine == "parakeet" {
            roots.push(self.runtimes_dir().join("kokoro"));
        }
        if version.is_empty() || version == "latest" {
            return roots;
        }
        roots
            .iter()
            .filter_map(|root| fs::read_dir(root).ok())
            .flat_map(|entries| entries.flatten().map(|e| e.path()))
            .filter(|p| p.is_dir() && runtime_dir_matches_version(p, version))
            .collect()
    }

    pub fn tts_ready(&self, manifest: &Manifest) -> bool {
        self.runtime_binary("kokoro", manifest).is_some()
            && manifest
                .models
                .iter()
                .any(|m| m.kind == "tts" && self.model_installed(m))
    }

    fn resolve_tts_backend(&self, tts_id: &str, manifest: &Manifest, hw: &HardwareInfo) -> Option<TtsBackend> {
        let model_spec = manifest
            .model(tts_id)
            .filter(|m| m.engine == "kokoro" && self.model_installed(m))
            .or_else(|| {
                manifest
                    .models
                    .iter()
                    .find(|m| m.kind == "tts" && m.engine == "kokoro" && self.model_installed(m))
            })?;
        let (binary, _) = self.runtime_binary("kokoro", manifest)?;
        let library = runtime_library_near(&binary, crate::tts::C_API_LIBRARY);
        let dir = self.models_dir().join(&model_spec.extract_dir);
        let model = find_file_recursive(&dir, "model.onnx")?;
        let voices = find_file_recursive(&dir, "voices.bin")?;
        let tokens = find_file_recursive(&dir, "tokens.txt")?;
        let data_dir = find_dir_recursive(&dir, "espeak-ng-data")?;
        let dict_dir = find_dir_recursive(&dir, "dict");
        let mut lexicons = Vec::new();
        for name in ["lexicon-us-en.txt", "lexicon-gb-en.txt", "lexicon-zh.txt"] {
            if let Some(p) = find_file_recursive(&dir, name) {
                lexicons.push(p);
            }
        }
        Some(TtsBackend {
            family: TtsFamily::Kokoro,
            binary,
            library,
            model,
            voices,
            tokens,
            data_dir,
            dict_dir,
            lexicons,
            model_id: model_spec.id.clone(),
            threads: (hw.cpu_cores / 2).max(2),
        })
    }

    pub fn profile_ready(&self, profile: &HardwareProfile, manifest: &Manifest) -> bool {
        let llm_ok = manifest
            .model(&profile.llm_model)
            .map(|m| self.model_installed(m))
            .unwrap_or(false);
        let stt_ok = manifest
            .model(&profile.stt_model)
            .map(|m| self.model_installed(m))
            .unwrap_or(false)
            || profile
                .stt_fallback
                .as_deref()
                .and_then(|id| manifest.model(id))
                .map(|m| self.model_installed(m))
                .unwrap_or(false);
        llm_ok && stt_ok && self.profile_tts_ready(profile, manifest)
    }

    pub fn profile_tts_ready(&self, profile: &HardwareProfile, manifest: &Manifest) -> bool {
        if profile.tts_model.is_empty() {
            return true;
        }
        let model_ok = manifest
            .model(&profile.tts_model)
            .map(|m| self.model_installed(m))
            .unwrap_or(false);
        let extras_ok = profile_extra_tts_models(profile, manifest)
            .iter()
            .all(|m| self.model_installed(m));
        model_ok && extras_ok && self.runtime_binary("kokoro", manifest).is_some()
    }

    fn resolve_vits_backend(&self, voice: &VitsVoice, manifest: &Manifest, hw: &HardwareInfo) -> Option<TtsBackend> {
        let spec = manifest
            .model(voice.model_id)
            .filter(|m| m.engine == "vits" && self.model_installed(m))?;
        let (binary, _) = self.runtime_binary("kokoro", manifest)?;
        let (model, tokens, data_dir) = find_vits_files(&self.models_dir().join(&spec.extract_dir))?;
        Some(TtsBackend {
            family: TtsFamily::Vits,
            binary,
            library: None,
            model,
            voices: PathBuf::new(),
            tokens,
            data_dir,
            dict_dir: None,
            lexicons: Vec::new(),
            model_id: spec.id.clone(),
            threads: (hw.cpu_cores / 2).max(2),
        })
    }

    fn route_vits(&self, body: &Value, voice: &str, manifest: &Manifest, hw: &HardwareInfo) -> VitsRoute {
        let Some(wanted) = vits_voice_for_request(body, voice) else {
            return VitsRoute::Kokoro;
        };
        if let Some(backend) = self.resolve_vits_backend(wanted, manifest, hw) {
            return VitsRoute::Vits(backend);
        }
        let installed = VITS_VOICES
            .iter()
            .filter(|v| v.lang == wanted.lang)
            .find_map(|v| self.resolve_vits_backend(v, manifest, hw));
        match installed {
            Some(backend) => VitsRoute::Vits(backend),
            None if wanted.lang == "de" => VitsRoute::KokoroFallback {
                voice: if wanted.gender == "男" { "am_michael" } else { "af_heart" },
                lang: "de",
            },
            None => VitsRoute::Missing(format!("Voce {} non ancora scaricata.", wanted.name)),
        }
    }

    pub fn keep_alive(&mut self) -> bool {
        let loaded = self.loaded_profile.is_some();
        if loaded {
            self.touch();
        }
        loaded
    }

    fn alive(&mut self) -> bool {
        fn runs(w: &mut WorkerProcess) -> bool {
            matches!(w.child.try_wait(), Ok(None))
        }
        let llm = self.llm.as_mut().is_some_and(runs);
        let stt = match self.stt.as_mut() {
            Some(SttBackend::WhisperServer(w)) => runs(w),
            Some(_) => true,
            None => false,
        };
        llm && stt
    }

    pub fn touch(&mut self) {
        self.last_activity = Instant::now();
    }

    pub fn unload(&mut self) -> bool {
        let had_any = self.llm.is_some() || self.stt.is_some() || self.tts.is_some() || self.loaded_profile.is_some();
        if let Some(mut w) = self.llm.take() {
            let _ = w.child.kill();
            let _ = w.child.wait();
        }
        if let Some(mut w) = self.stt.take() {
            w.kill();
        }
        self.tts = None;
        crate::tts::release();
        crate::stt::release();
        self.loaded_profile = None;
        self.loaded_request = None;
        had_any
    }

    pub fn load_profile(
        &mut self,
        requested: &str,
        manifest: &Manifest,
        hw: &HardwareInfo,
    ) -> Result<MemoryGuardResult, String> {
        if self.loaded_request.as_deref() == Some(requested) && self.alive() {
            if let Some(guard) = self.last_guard.clone() {
                self.touch();
                return Ok(guard);
            }
        }
        if self.llm_on_gpu && self.llm.as_mut().is_some_and(|w| !matches!(w.child.try_wait(), Ok(None))) {
            eprintln!("katydid-sidecar: llama-server stopped while using the GPU, continuing on the CPU");
            self.gpu_failed = true;
        }
        let guard = hardware::guard_profile(requested, hw, manifest);
        if self.loaded_profile.as_deref() == Some(guard.effective_profile.as_str())
            && self.alive()
        {
            self.touch();
            self.last_guard = Some(guard.clone());
            return Ok(guard);
        }

        self.unload();
        let profile = manifest
            .profile(&guard.effective_profile)
            .ok_or_else(|| format!("Profilo non trovato: {}", guard.effective_profile))?;

        let llm_model = manifest
            .model(&profile.llm_model)
            .ok_or_else(|| format!("Modello LLM non trovato: {}", profile.llm_model))?;
        let stt_model = manifest
            .model(&profile.stt_model)
            .filter(|m| self.model_installed(m))
            .or_else(|| {
                profile
                    .stt_fallback
                    .as_deref()
                    .and_then(|id| manifest.model(id))
                    .filter(|m| self.model_installed(m))
            })
            .ok_or_else(|| "Modello STT non ancora scaricato".to_string())?;

        if !self.model_installed(llm_model) {
            return Err(format!("Modello LLM non ancora scaricato: {}", llm_model.display_name));
        }

        let (llama_bin, _) = self
            .runtime_binary("llama.cpp", manifest)
            .ok_or_else(|| "Motore llama-server non ancora scaricato".to_string())?;

        let stt_threads = stt_threads(&stt_model.engine, hw.cpu_cores);
        let stt_backend = if stt_model.engine == "parakeet" {
            let (bin, _) = self
                .runtime_binary("parakeet", manifest)
                .ok_or_else(|| "Motore sherpa-onnx-offline non ancora scaricato".to_string())?;
            let dir = self.models_dir().join(&stt_model.extract_dir);
            let encoder = find_file_matching(&dir, "encoder", ".onnx")
                .ok_or_else(|| "File encoder.onnx di Parakeet mancante".to_string())?;
            let decoder = find_file_matching(&dir, "decoder", ".onnx")
                .ok_or_else(|| "File decoder.onnx di Parakeet mancante".to_string())?;
            let joiner = find_file_matching(&dir, "joiner", ".onnx")
                .ok_or_else(|| "File joiner.onnx di Parakeet mancante".to_string())?;
            let tokens = find_file_recursive(&dir, "tokens.txt")
                .ok_or_else(|| "File tokens.txt di Parakeet mancante".to_string())?;
            SttBackend::Parakeet {
                binary: bin,
                encoder,
                decoder,
                joiner,
                tokens,
                model_id: stt_model.id.clone(),
                threads: stt_threads,
            }
        } else {
            let (whisper_bin, is_cli) = self
                .runtime_binary("whisper.cpp", manifest)
                .ok_or_else(|| "Motore whisper.cpp non ancora scaricato".to_string())?;
            if is_cli {
                SttBackend::WhisperCli {
                    binary: whisper_bin,
                    model: self.model_path(stt_model),
                    model_id: stt_model.id.clone(),
                    threads: stt_threads,
                }
            } else {
                let stt_port = allocate_port()?;
                let mut stt_cmd = Command::new(&whisper_bin);
                stt_cmd
                    .arg("-m")
                    .arg(self.model_path(stt_model))
                    .arg("--host")
                    .arg("127.0.0.1")
                    .arg("--port")
                    .arg(stt_port.to_string())
                    .arg("-bs")
                    .arg("1")
                    .arg("-bo")
                    .arg("1")
                    .arg("-nt")
                    .arg("-t")
                    .arg(stt_threads.to_string())
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                hide_window(&mut stt_cmd);
                let stt_child = stt_cmd
                    .spawn()
                    .map_err(|e| format!("Impossibile avviare whisper-server: {e}"))?;
                SttBackend::WhisperServer(WorkerProcess {
                    child: stt_child,
                    port: stt_port,
                    model_id: stt_model.id.clone(),
                })
            }
        };

        let stt_health_port = match &stt_backend {
            SttBackend::WhisperServer(w) => Some(w.port),
            _ => None,
        };
        if let Some(model) = stt_backend.call().parakeet_model() {
            crate::stt::warm(model);
        }
        self.stt = Some(stt_backend);
        if let Some(port) = stt_health_port {
            if let Err(e) = wait_health(port, "/", Duration::from_secs(60)) {
                self.unload();
                return Err(format!("whisper-server non pronto: {e}"));
            }
        }

        let gpu = uses_gpu(&llama_bin, hw) && !self.gpu_failed;
        let model_path = self.model_path(llm_model);
        let mut started = start_llama(&llama_bin, &model_path, &llm_model.id, profile, hw, gpu);
        self.llm_on_gpu = gpu && started.is_ok();
        if let (true, Err(e)) = (gpu, &started) {
            eprintln!("katydid-sidecar: llama-server did not start on the GPU ({e}), using the CPU");
            started = start_llama(&llama_bin, &model_path, &llm_model.id, profile, hw, false);
        }
        match started {
            Ok(w) => self.llm = Some(w),
            Err(e) => {
                self.unload();
                return Err(e);
            }
        }

        self.tts = self.resolve_tts_backend(&profile.tts_model, manifest, hw);
        self.loaded_profile = Some(guard.effective_profile.clone());
        self.loaded_request = Some(requested.to_string());
        self.last_guard = Some(guard.clone());
        self.touch();
        Ok(guard)
    }

    pub fn prepare_chat(&mut self, mut body: Value, manifest: &Manifest) -> Result<ChatJob, (u16, String)> {
        self.touch();
        let Some(ref llm) = self.llm else {
            return Err((503, "Modello locale non caricato. Chiama /v1/katydid/load o scarica un profilo.".into()));
        };
        if let Some(obj) = body.as_object_mut() {
            obj.entry("temperature".to_string()).or_insert_with(|| json!(0.2));
            obj.entry("chat_template_kwargs".to_string())
                .or_insert_with(|| json!({ "enable_thinking": false }));
            if let Some(msgs) = obj.get_mut("messages").and_then(|m| m.as_array_mut()) {
                let has_system = msgs.iter().any(|m| m.get("role").and_then(|r| r.as_str()) == Some("system"));
                if !has_system {
                    msgs.insert(
                        0,
                        json!({ "role": "system", "content": manifest.defaults.prompts.translate_system }),
                    );
                }
            }
        }

        Ok(ChatJob { port: llm.port, body })
    }

    pub fn prepare_transcribe(&mut self) -> Result<SttCall, (u16, String)> {
        self.touch();
        self.stt
            .as_ref()
            .map(SttBackend::call)
            .ok_or_else(|| (503, "Motore trascrizione locale non caricato.".into()))
    }

    pub fn prepare_speech(
        &mut self,
        body: &Value,
        manifest: &Manifest,
        hw: &HardwareInfo,
    ) -> Result<SpeechJob, (u16, String)> {
        self.touch();
        let text = body
            .get("input")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if text.is_empty() {
            return Err((400, "Testo vuoto per sintesi vocale".into()));
        }
        let voice = body
            .get("voice")
            .and_then(|v| v.as_str())
            .unwrap_or("af_heart");
        let fmt = body
            .get("response_format")
            .and_then(|v| v.as_str())
            .unwrap_or("pcm")
            .to_lowercase();
        let speed = body
            .get("speed")
            .and_then(|v| v.as_f64())
            .unwrap_or(1.0)
            .clamp(0.5, 2.0);

        let mut voice = voice;
        let mut lang_override = None;
        match self.route_vits(body, voice, manifest, hw) {
            VitsRoute::Vits(backend) => {
                return Ok(SpeechJob {
                    backend,
                    text: text.to_string(),
                    sid: 0,
                    speed: speed as f32,
                    lang: None,
                    wav: fmt == "wav",
                })
            }
            VitsRoute::Missing(msg) => return Err((503, msg)),
            VitsRoute::KokoroFallback { voice: v, lang } => {
                voice = v;
                lang_override = Some(lang);
            }
            VitsRoute::Kokoro => {}
        }

        if self.tts.is_none() {
            let model_hint = body
                .get("model")
                .and_then(|v| v.as_str())
                .unwrap_or("kokoro-multi-lang-v1_0");
            self.tts = self.resolve_tts_backend(model_hint, manifest, hw);
        }
        let Some(ref tts) = self.tts else {
            return Err((503, "Motore vocale Kokoro TTS non ancora scaricato.".into()));
        };

        Ok(SpeechJob {
            backend: tts.clone(),
            text: text.to_string(),
            sid: resolve_kokoro_sid(voice),
            speed: speed as f32,
            lang: lang_override.or_else(|| kokoro_lang(body, voice)).map(str::to_string),
            wav: fmt == "wav",
        })
    }
}

impl Drop for WorkerManager {
    fn drop(&mut self) {
        self.unload();
    }
}

pub fn stt_threads(engine: &str, cpu_cores: usize) -> usize {
    let max = if engine == "parakeet" { 4 } else { 8 };
    (cpu_cores / 2).clamp(2, max)
}

pub(crate) fn allocate_port() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind port failed: {e}"))?;
    listener
        .local_addr()
        .map(|a| a.port())
        .map_err(|e| format!("local_addr failed: {e}"))
}

fn start_llama(binary: &Path, model: &Path, model_id: &str, profile: &HardwareProfile, hw: &HardwareInfo, gpu: bool) -> Result<WorkerProcess, String> {
    let port = allocate_port()?;
    let mut cmd = Command::new(binary);
    cmd.arg("-m")
        .arg(model)
        .args(["--host", "127.0.0.1", "--port", &port.to_string()])
        .args(["-c", &profile.llm_params.ctx_size.to_string()])
        .args(["-t", &(hw.cpu_cores / 2).clamp(2, 8).to_string()])
        .args(["-np", "2", "-kvu"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if gpu && hw.accelerator == "metal" {
        cmd.args(["-ngl", &profile.llm_params.gpu_layers.to_string()]);
    } else {
        cmd.args(llama_device_args(gpu, hw));
    }
    if profile.llm_params.flash_attn {
        cmd.args(["-fa", "on"]);
    }
    hide_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("Impossibile avviare llama-server: {e}"))?;
    if let Err(e) = wait_ready(&mut child, port, "/health", Duration::from_secs(120)) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("llama-server non pronto: {e}"));
    }
    Ok(WorkerProcess { child, port, model_id: model_id.to_string() })
}

pub(crate) fn wait_ready(child: &mut std::process::Child, port: u16, path: &str, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("processo terminato durante il caricamento ({status})"));
        }
        if wait_health(port, path, Duration::from_secs(1)).is_ok() {
            return Ok(());
        }
    }
    Err("timeout attesa avvio worker".to_string())
}

pub(crate) fn wait_health(port: u16, path: &str, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    let url = format!("http://127.0.0.1:{port}{path}");
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_millis(500))
        .timeout_read(Duration::from_secs(1))
        .build();
    while Instant::now() < deadline {
        if let Ok(resp) = agent.get(&url).call() {
            if resp.status() < 500 {
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err("timeout attesa avvio worker".to_string())
}

fn runtime_dir_matches_version(dir: &Path, version: &str) -> bool {
    let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let bare = version.trim_start_matches('v');
    name.split(|c: char| c == '-' || c == '_')
        .any(|part| part.trim_start_matches('v') == bare)
}

pub(crate) fn runtime_library_near(binary: &Path, filename: &str) -> Option<PathBuf> {
    let root = binary.parent()?.parent()?;
    ["lib", "bin"]
        .iter()
        .map(|d| root.join(d).join(filename))
        .find(|p| p.is_file())
}

pub(crate) fn find_file_recursive(dir: &Path, filename: &str) -> Option<PathBuf> {
    if !dir.exists() {
        return None;
    }
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() && p.file_name().and_then(|n| n.to_str()) == Some(filename) {
            return Some(p);
        }
        if p.is_dir() {
            if let Some(found) = find_file_recursive(&p, filename) {
                return Some(found);
            }
        }
    }
    None
}

fn find_dir_recursive(dir: &Path, dirname: &str) -> Option<PathBuf> {
    if !dir.exists() {
        return None;
    }
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if p.file_name().and_then(|n| n.to_str()) == Some(dirname) {
                return Some(p);
            }
            if let Some(found) = find_dir_recursive(&p, dirname) {
                return Some(found);
            }
        }
    }
    None
}

pub const KOKORO_SPEAKERS: [&str; 54] = [
    "af_alloy", "af_aoede", "af_bella", "af_heart", "af_jessica", "af_kore", "af_nicole", "af_nova",
    "af_river", "af_sarah", "af_sky", "am_adam", "am_echo", "am_eric", "am_fenrir", "am_liam",
    "am_michael", "am_onyx", "am_puck", "am_santa", "bf_alice", "bf_emma", "bf_isabella", "bf_lily",
    "bm_daniel", "bm_fable", "bm_george", "bm_lewis", "ef_dora", "em_alex", "ff_siwis", "hf_alpha",
    "hf_beta", "hm_omega", "hm_psi", "if_sara", "im_nicola", "jf_alpha", "jf_gongitsune",
    "jf_nezumi", "jf_tebukuro", "jm_kumo", "pf_dora", "pm_alex", "pm_santa", "zf_xiaobei",
    "zf_xiaoni", "zf_xiaoxiao", "zf_xiaoyi", "zm_yunjian", "zm_yunxi", "zm_yunxia", "zm_yunyang",
    "em_santa",
];

pub fn resolve_kokoro_sid(voice: &str) -> u32 {
    let v = voice.trim().to_lowercase();
    if let Ok(n) = v.parse::<u32>() {
        return n;
    }
    KOKORO_SPEAKERS
        .iter()
        .position(|name| *name == v)
        .map(|i| i as u32)
        .unwrap_or(3)
}

enum VitsRoute {
    Kokoro,
    Vits(TtsBackend),
    KokoroFallback { voice: &'static str, lang: &'static str },
    Missing(String),
}

pub struct VitsVoice {
    pub id: &'static str,
    pub model_id: &'static str,
    pub name: &'static str,
    pub lang: &'static str,
    pub gender: &'static str,
}

pub const VITS_VOICES: [VitsVoice; 3] = [
    VitsVoice {
        id: "de_kerstin",
        model_id: "vits-piper-de_DE-kerstin-low",
        name: "Kerstin",
        lang: "de",
        gender: "女",
    },
    VitsVoice {
        id: "de_thorsten",
        model_id: "vits-piper-de_DE-thorsten-medium",
        name: "Thorsten",
        lang: "de",
        gender: "男",
    },
    VitsVoice {
        id: "ko_kss",
        model_id: "vits-mimic3-ko_KO-kss_low",
        name: "KSS",
        lang: "ko",
        gender: "女",
    },
];

const KOKORO_CATALOG: [(&str, &str, &str, &str); 13] = [
    ("if_sara", "Sara", "it", "女"),
    ("im_nicola", "Nicola", "it", "男"),
    ("af_heart", "Heart", "en", "女"),
    ("am_michael", "Michael", "en", "男"),
    ("ef_dora", "Dora", "es", "女"),
    ("em_alex", "Alex", "es", "男"),
    ("ff_siwis", "Siwis", "fr", "女"),
    ("jf_alpha", "Alpha", "ja", "女"),
    ("jm_kumo", "Kumo", "ja", "男"),
    ("pf_dora", "Dora", "pt", "女"),
    ("pm_alex", "Alex", "pt", "男"),
    ("zf_xiaobei", "Xiaobei", "zh", "女"),
    ("zm_yunjian", "Yunjian", "zh", "男"),
];

pub fn voices_catalog() -> Value {
    let kokoro = KOKORO_CATALOG.iter().map(|(id, name, lang, gender)| {
        json!({
            "id": id,
            "name": name,
            "lang": lang,
            "gender": gender,
            "model": "kokoro-multi-lang-v1_0",
            "experimental": *lang == "ja",
        })
    });
    let vits = VITS_VOICES.iter().map(|v| {
        json!({
            "id": v.id,
            "name": v.name,
            "lang": v.lang,
            "gender": v.gender,
            "model": v.model_id,
            "experimental": false,
        })
    });
    json!({
        "model": "kokoro-multi-lang-v1_0",
        "voices": kokoro.chain(vits).collect::<Vec<_>>(),
    })
}

pub fn vits_voice(voice: &str) -> Option<&'static VitsVoice> {
    let v = voice.trim().to_lowercase();
    VITS_VOICES.iter().find(|x| x.id == v)
}

pub fn vits_voice_for_request(body: &Value, voice: &str) -> Option<&'static VitsVoice> {
    if let Some(v) = vits_voice(voice) {
        return Some(v);
    }
    let language = body.get("language").and_then(|v| v.as_str())?.trim().to_lowercase();
    let base = language.split(|c| c == '-' || c == '_').next().unwrap_or("");
    let male = voice.trim().to_lowercase().chars().nth(1) == Some('m');
    let mut candidates = VITS_VOICES.iter().filter(|v| v.lang == base);
    let first = candidates.next()?;
    let wanted = if male { "男" } else { "女" };
    Some(
        std::iter::once(first)
            .chain(candidates)
            .find(|v| v.gender == wanted)
            .unwrap_or(first),
    )
}

pub fn profile_extra_tts_models<'a>(profile: &HardwareProfile, manifest: &'a Manifest) -> Vec<&'a ModelSpec> {
    profile
        .tts_extra_models
        .iter()
        .filter_map(|id| manifest.model(id))
        .filter(|m| m.kind == "tts")
        .collect()
}

fn find_vits_files(dir: &Path) -> Option<(PathBuf, PathBuf, PathBuf)> {
    let model = find_file_matching(dir, "", ".onnx")?;
    let tokens = find_file_recursive(dir, "tokens.txt")?;
    let data_dir = find_dir_recursive(dir, "espeak-ng-data")?;
    Some((model, tokens, data_dir))
}

pub fn vits_cli_args(backend: &TtsBackend, speed: f32, out_wav: &Path) -> Vec<String> {
    let speed = if speed > 0.0 { speed } else { 1.0 };
    vec![
        format!("--vits-model={}", backend.model.display()),
        format!("--vits-tokens={}", backend.tokens.display()),
        format!("--vits-data-dir={}", backend.data_dir.display()),
        format!("--vits-length-scale={:.3}", 1.0 / speed),
        format!("--num-threads={}", backend.threads),
        "--sid=0".to_string(),
        format!("--output-filename={}", out_wav.display()),
    ]
}

pub fn kokoro_lang_for_voice(voice: &str) -> Option<&'static str> {
    let v = voice.trim().to_lowercase();
    let name = match v.parse::<usize>() {
        Ok(n) => *KOKORO_SPEAKERS.get(n)?,
        Err(_) => v.as_str(),
    };
    match name.chars().next()? {
        'a' => Some("en-us"),
        'b' => Some("en"),
        'e' => Some("es"),
        'f' => Some("fr"),
        'h' => Some("hi"),
        'i' => Some("it"),
        'j' => Some("ja"),
        'p' => Some("pt-br"),
        _ => None,
    }
}

pub fn kokoro_lang_for_language(language: &str) -> Option<&'static str> {
    let l = language.trim().to_lowercase().replace('_', "-");
    let mut parts = l.split('-');
    let base = parts.next().unwrap_or("");
    let region = parts.next().unwrap_or("");
    match base {
        "en" if region == "gb" || region == "uk" => Some("en"),
        "en" => Some("en-us"),
        "es" => Some("es"),
        "fr" => Some("fr"),
        "hi" => Some("hi"),
        "it" => Some("it"),
        "ja" => Some("ja"),
        "pt" => Some("pt-br"),
        "de" => Some("de"),
        _ => None,
    }
}

pub fn kokoro_lang(body: &Value, voice: &str) -> Option<&'static str> {
    let explicit = body
        .get("language")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty());
    match explicit {
        Some(l) if is_chinese_language(l) => None,
        Some(l) => kokoro_lang_for_language(l).or_else(|| kokoro_lang_for_voice(voice)),
        None => kokoro_lang_for_voice(voice),
    }
}

fn is_chinese_language(language: &str) -> bool {
    let l = language.trim().to_lowercase();
    l == "zh" || l == "cmn" || l.starts_with("zh-") || l.starts_with("zh_")
}

pub fn wav_to_pcm24k(wav: &[u8]) -> Result<Vec<u8>, String> {
    if wav.len() < 44 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err("WAV output non valido".into());
    }
    let mut audio_fmt = 1u16;
    let mut channels = 1u16;
    let mut sample_rate = 24000u32;
    let mut bits_per_sample = 16u16;
    let mut data_slice: Option<&[u8]> = None;

    let mut pos = 12usize;
    while pos + 8 <= wav.len() {
        let id = &wav[pos..pos + 4];
        let size = u32::from_le_bytes([wav[pos + 4], wav[pos + 5], wav[pos + 6], wav[pos + 7]]) as usize;
        let start = pos + 8;
        let end = (start + size).min(wav.len());
        if id == b"fmt " && end - start >= 16 {
            audio_fmt = u16::from_le_bytes([wav[start], wav[start + 1]]);
            channels = u16::from_le_bytes([wav[start + 2], wav[start + 3]]).max(1);
            sample_rate = u32::from_le_bytes([wav[start + 4], wav[start + 5], wav[start + 6], wav[start + 7]]).max(8000);
            bits_per_sample = u16::from_le_bytes([wav[start + 14], wav[start + 15]]);
        } else if id == b"data" {
            data_slice = Some(&wav[start..end]);
            break;
        }
        pos = start + size + (size & 1);
    }

    let data = data_slice.ok_or_else(|| "Chunk data mancante nel WAV".to_string())?;
    if audio_fmt == 1 && channels == 1 && bits_per_sample == 16 && sample_rate == 24000 {
        let even = data.len() & !1;
        return Ok(data[..even].to_vec());
    }

    let ch = channels as usize;
    let mono: Vec<f32> = if audio_fmt == 3 && bits_per_sample == 32 {
        let frames = data.len() / (4 * ch);
        (0..frames)
            .map(|f| {
                let mut sum = 0.0f32;
                for c in 0..ch {
                    let o = (f * ch + c) * 4;
                    sum += f32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
                }
                (sum / ch as f32).clamp(-1.0, 1.0)
            })
            .collect()
    } else if audio_fmt == 1 && bits_per_sample == 16 {
        let frames = data.len() / (2 * ch);
        (0..frames)
            .map(|f| {
                let mut sum = 0.0f32;
                for c in 0..ch {
                    let o = (f * ch + c) * 2;
                    sum += i16::from_le_bytes([data[o], data[o + 1]]) as f32 / 32768.0;
                }
                (sum / ch as f32).clamp(-1.0, 1.0)
            })
            .collect()
    } else {
        return Err(format!("Formato WAV non supportato: fmt={audio_fmt} bits={bits_per_sample}"));
    };

    if mono.is_empty() {
        return Ok(Vec::new());
    }
    Ok(resample_f32_to_pcm24k(&mono, sample_rate))
}

pub fn resample_f32_to_pcm24k(mono: &[f32], sample_rate: u32) -> Vec<u8> {
    if mono.is_empty() {
        return Vec::new();
    }
    let sample_rate = sample_rate.max(8000);
    let out_len = ((mono.len() as u64) * 24000 / sample_rate as u64).max(1) as usize;
    let mut pcm = Vec::with_capacity(out_len * 2);
    let ratio = sample_rate as f64 / 24000.0;
    for i in 0..out_len {
        let src_pos = i as f64 * ratio;
        let idx = (src_pos as usize).min(mono.len() - 1);
        let next = (idx + 1).min(mono.len() - 1);
        let frac = (src_pos - idx as f64) as f32;
        let sample = mono[idx] * (1.0 - frac) + mono[next] * frac;
        let s16 = (sample * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
        pcm.extend_from_slice(&s16.to_le_bytes());
    }
    pcm
}

pub(crate) fn find_file_matching(dir: &Path, prefix: &str, suffix: &str) -> Option<PathBuf> {
    if !dir.exists() {
        return None;
    }
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                let lower = name.to_lowercase();
                if lower.starts_with(prefix) && lower.ends_with(suffix) {
                    return Some(p);
                }
            }
        }
        if p.is_dir() {
            if let Some(found) = find_file_matching(&p, prefix, suffix) {
                return Some(found);
            }
        }
    }
    None
}

fn write_temp_wav(wav: &[u8]) -> Result<PathBuf, String> {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("katydid-stt-{}-{seq}.wav", std::process::id()));
    fs::write(&path, wav).map_err(|e| format!("write temp wav failed: {e}"))?;
    Ok(path)
}

pub fn parse_parakeet_output(stdout: &str, stderr: &str) -> String {
    for stream in [stdout, stderr] {
        for line in stream.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('{') && trimmed.contains("\"text\"") {
                if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
                    if let Some(t) = v.get("text").and_then(|x| x.as_str()) {
                        return t.trim().to_string();
                    }
                }
            }
        }
    }
    for stream in [stdout, stderr] {
        let mut after_wav = false;
        for line in stream.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.to_lowercase().ends_with(".wav") {
                after_wav = true;
                continue;
            }
            if after_wav {
                if trimmed.starts_with("----") {
                    break;
                }
                return trimmed.to_string();
            }
        }
    }
    String::new()
}

pub(crate) fn hide_window(cmd: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = cmd;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_parakeet_json_and_plain_outputs() {
        let json_out = "C:\\Temp\\katydid-stt-1.wav\n{\"lang\":\"\",\"text\":\" Ciao a tutti, benvenuti.\",\"tokens\":[]}\n----\nElapsed seconds: 0.42\n";
        assert_eq!(parse_parakeet_output(json_out, ""), "Ciao a tutti, benvenuti.");

        let plain_stderr = "Started\n/tmp/katydid-stt-2.wav\nBuongiorno dal team.\n----\nnum threads: 4\n";
        assert_eq!(parse_parakeet_output("", plain_stderr), "Buongiorno dal team.");
    }

    #[test]
    fn ignores_runtimes_from_other_sherpa_versions() {
        assert!(runtime_dir_matches_version(Path::new("/r/parakeet/sherpa-onnx-v1.13.8-linux-x64-shared"), "v1.13.8"));
        assert!(!runtime_dir_matches_version(Path::new("/r/parakeet/sherpa-onnx-v2.0.3-linux-x64-static"), "v1.13.8"));
        assert!(!runtime_dir_matches_version(Path::new("/r/parakeet/sherpa-onnx-v1.13.80-linux-x64-shared"), "v1.13.8"));
    }

    #[test]
    fn resolves_kokoro_voice_sids() {
        assert_eq!(resolve_kokoro_sid("if_sara"), 35);
        assert_eq!(resolve_kokoro_sid("im_nicola"), 36);
        assert_eq!(resolve_kokoro_sid("af_heart"), 3);
        assert_eq!(resolve_kokoro_sid("ff_siwis"), 30);
        assert_eq!(resolve_kokoro_sid("zf_xiaobei"), 45);
        assert_eq!(resolve_kokoro_sid("bm_george"), 26);
        assert_eq!(resolve_kokoro_sid("bm_fable"), 25);
        assert_eq!(resolve_kokoro_sid("em_santa"), 53);
        assert_eq!(resolve_kokoro_sid("zm_yunjian"), 49);
        assert_eq!(resolve_kokoro_sid("PF_Dora"), 42);
        assert_eq!(resolve_kokoro_sid("21"), 21);
        assert_eq!(resolve_kokoro_sid("unknown"), 3);
    }

    #[test]
    fn picks_espeak_language_for_kokoro_voices() {
        assert_eq!(kokoro_lang_for_voice("if_sara"), Some("it"));
        assert_eq!(kokoro_lang_for_voice("im_nicola"), Some("it"));
        assert_eq!(kokoro_lang_for_voice("af_heart"), Some("en-us"));
        assert_eq!(kokoro_lang_for_voice("bm_george"), Some("en"));
        assert_eq!(kokoro_lang_for_voice("ef_dora"), Some("es"));
        assert_eq!(kokoro_lang_for_voice("ff_siwis"), Some("fr"));
        assert_eq!(kokoro_lang_for_voice("hf_alpha"), Some("hi"));
        assert_eq!(kokoro_lang_for_voice("jf_alpha"), Some("ja"));
        assert_eq!(kokoro_lang_for_voice("pm_alex"), Some("pt-br"));
        assert_eq!(kokoro_lang_for_voice("zf_xiaobei"), None);
        assert_eq!(kokoro_lang_for_voice("35"), Some("it"));
        assert_eq!(kokoro_lang_for_voice("99"), None);
    }

    #[test]
    fn request_language_overrides_voice_language() {
        let voice_only = json!({ "voice": "if_sara" });
        assert_eq!(kokoro_lang(&voice_only, "if_sara"), Some("it"));
        assert_eq!(kokoro_lang(&json!({ "language": "es-ES" }), "if_sara"), Some("es"));
        assert_eq!(kokoro_lang(&json!({ "language": "en-GB" }), "af_heart"), Some("en"));
        assert_eq!(kokoro_lang(&json!({ "language": "pt" }), "af_heart"), Some("pt-br"));
        assert_eq!(kokoro_lang(&json!({ "language": "zh-CN" }), "af_heart"), None);
        assert_eq!(kokoro_lang(&json!({ "language": "xx" }), "if_sara"), Some("it"));
        assert_eq!(kokoro_lang(&json!({ "language": "" }), "ff_siwis"), Some("fr"));
    }

    #[test]
    fn profile_is_not_ready_without_tts_model_and_runtime() {
        let manifest = Manifest::bundled();
        let profile = manifest.profiles[0].clone();
        let root = std::env::temp_dir().join(format!("katydid-profile-ready-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut w = WorkerManager::new(root.clone());
        let touch = |p: PathBuf| {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b"x").unwrap();
        };
        let llm = manifest.model(&profile.llm_model).unwrap();
        touch(w.model_path(llm));
        let stt = manifest.model(&profile.stt_model).unwrap();
        if stt.extract_dir.is_empty() {
            touch(w.model_path(stt));
        } else {
            let dir = w.models_dir().join(&stt.extract_dir);
            touch(dir.join("tokens.txt"));
            touch(dir.join("encoder.int8.onnx"));
        }
        assert!(!w.profile_ready(&profile, &manifest));

        let tts = manifest.model(&profile.tts_model).unwrap();
        let tts_dir = w.models_dir().join(&tts.extract_dir).join("kokoro-multi-lang-v1_0");
        for f in ["model.onnx", "voices.bin", "tokens.txt", "espeak-ng-data/phontab"] {
            touch(tts_dir.join(f));
        }
        assert!(!w.profile_ready(&profile, &manifest));

        let rt = &manifest.runtimes["kokoro"];
        let bin = if cfg!(target_os = "windows") { &rt.binary_windows } else { &rt.binary_unix };
        let rt_dir = format!("sherpa-onnx-{}-linux-x64-shared", rt.version);
        touch(w.runtimes_dir().join("kokoro").join(rt_dir).join("bin").join(bin));
        assert!(!w.profile_ready(&profile, &manifest));

        for extra in profile_extra_tts_models(&profile, &manifest) {
            let dir = w.models_dir().join(&extra.extract_dir).join(&extra.id);
            touch(dir.join("voice.onnx"));
            touch(dir.join("tokens.txt"));
            touch(dir.join("espeak-ng-data").join("phontab"));
        }
        assert!(w.profile_ready(&profile, &manifest));
        let hw = crate::hardware::detect(&manifest);
        let de = w.prepare_speech(&json!({ "input": "Hallo", "voice": "de_thorsten" }), &manifest, &hw).unwrap();
        assert_eq!(de.backend.family, TtsFamily::Vits);
        assert_eq!(de.backend.model_id, "vits-piper-de_DE-thorsten-medium");
        let it = w.prepare_speech(&json!({ "input": "Ciao", "voice": "if_sara" }), &manifest, &hw).unwrap();
        assert_eq!(it.backend.family, TtsFamily::Kokoro);
        assert_eq!(it.lang.as_deref(), Some("it"));

        let mut no_tts = profile.clone();
        no_tts.tts_model.clear();
        let _ = fs::remove_dir_all(w.runtimes_dir());
        assert!(w.profile_ready(&no_tts, &manifest));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn routes_german_and_korean_to_vits_voices() {
        assert_eq!(vits_voice_for_request(&json!({}), "de_thorsten").unwrap().model_id, "vits-piper-de_DE-thorsten-medium");
        assert_eq!(vits_voice_for_request(&json!({}), "KO_KSS").unwrap().lang, "ko");
        assert!(vits_voice_for_request(&json!({}), "af_heart").is_none());
        assert!(vits_voice_for_request(&json!({ "language": "it" }), "if_sara").is_none());
        assert_eq!(vits_voice_for_request(&json!({ "language": "de-DE" }), "af_heart").unwrap().id, "de_kerstin");
        assert_eq!(vits_voice_for_request(&json!({ "language": "de" }), "am_michael").unwrap().id, "de_thorsten");
        assert_eq!(vits_voice_for_request(&json!({ "language": "ko" }), "am_michael").unwrap().id, "ko_kss");

        let manifest = Manifest::bundled();
        for v in &VITS_VOICES {
            let m = manifest.model(v.model_id).expect(v.model_id);
            assert_eq!(m.engine, "vits");
        }
        let root = std::env::temp_dir().join(format!("katydid-vits-route-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut w = WorkerManager::new(root.clone());
        let hw = crate::hardware::detect(&manifest);
        match w.route_vits(&json!({}), "de_thorsten", &manifest, &hw) {
            VitsRoute::KokoroFallback { voice, lang } => assert_eq!((voice, lang), ("am_michael", "de")),
            _ => panic!("German without its model should fall back to Kokoro"),
        }
        assert!(matches!(w.route_vits(&json!({}), "ko_kss", &manifest, &hw), VitsRoute::Missing(_)));
        assert!(w.prepare_speech(&json!({ "input": "안녕", "voice": "ko_kss" }), &manifest, &hw).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn voices_catalog_lists_every_language() {
        let cat = voices_catalog();
        let voices = cat["voices"].as_array().unwrap();
        for lang in ["it", "en", "es", "fr", "ja", "pt", "zh", "de", "ko"] {
            assert!(voices.iter().any(|v| v["lang"] == lang), "no voice for {lang}");
        }
        for v in voices {
            let id = v["id"].as_str().unwrap();
            if v["model"] == "kokoro-multi-lang-v1_0" {
                assert!(KOKORO_SPEAKERS.contains(&id), "{id} is not a Kokoro speaker");
            } else {
                assert!(vits_voice(id).is_some());
            }
        }
    }

    #[test]
    fn extracts_and_resamples_wav_to_pcm24k() {
        let samples: [i16; 4] = [0, 1000, -1000, 500];
        let mut wav = Vec::new();
        let data_len = (samples.len() * 2) as u32;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&24000u32.to_le_bytes());
        wav.extend_from_slice(&48000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for s in samples {
            wav.extend_from_slice(&s.to_le_bytes());
        }
        let pcm = wav_to_pcm24k(&wav).unwrap();
        assert_eq!(pcm.len(), 8);
        assert_eq!(i16::from_le_bytes([pcm[2], pcm[3]]), 1000);
    }
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod lifecycle_tests;
