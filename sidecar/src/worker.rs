use crate::hardware::{self, HardwareInfo, MemoryGuardResult};
use crate::manifest::{HardwareProfile, Manifest, ModelSpec};
use crate::vad::{self, VadOutcome};
use serde_json::{json, Value};
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub struct WorkerProcess {
    pub child: Child,
    pub port: u16,
    pub model_id: String,
}

pub struct WorkerManager {
    pub data_dir: PathBuf,
    pub llm: Option<WorkerProcess>,
    pub stt: Option<WorkerProcess>,
    pub loaded_profile: Option<String>,
    pub last_guard: Option<MemoryGuardResult>,
    pub last_activity: Instant,
}

impl WorkerManager {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            llm: None,
            stt: None,
            loaded_profile: None,
            last_guard: None,
            last_activity: Instant::now(),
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
        let p = self.model_path(model);
        p.exists() && p.metadata().map(|m| m.len() > 0).unwrap_or(false)
    }

    pub fn runtime_binary(&self, engine: &str, manifest: &Manifest) -> Option<PathBuf> {
        let rt = manifest.runtimes.get(engine)?;
        let bin_name = if cfg!(target_os = "windows") {
            &rt.binary_windows
        } else {
            &rt.binary_unix
        };
        let base = self.runtimes_dir().join(engine);
        find_file_recursive(&base, bin_name)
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
        llm_ok && stt_ok
    }

    pub fn touch(&mut self) {
        self.last_activity = Instant::now();
    }

    pub fn unload(&mut self) -> bool {
        let had_any = self.llm.is_some() || self.stt.is_some() || self.loaded_profile.is_some();
        if let Some(mut w) = self.llm.take() {
            let _ = w.child.kill();
            let _ = w.child.wait();
        }
        if let Some(mut w) = self.stt.take() {
            let _ = w.child.kill();
            let _ = w.child.wait();
        }
        self.loaded_profile = None;
        had_any
    }

    pub fn load_profile(
        &mut self,
        requested: &str,
        manifest: &Manifest,
        hw: &HardwareInfo,
    ) -> Result<MemoryGuardResult, String> {
        let guard = hardware::guard_profile(requested, hw, manifest);
        if self.loaded_profile.as_deref() == Some(guard.effective_profile.as_str())
            && self.llm.is_some()
            && self.stt.is_some()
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

        let llama_bin = self
            .runtime_binary("llama.cpp", manifest)
            .ok_or_else(|| "Motore llama-server non ancora scaricato".to_string())?;
        let whisper_bin = self
            .runtime_binary("whisper.cpp", manifest)
            .ok_or_else(|| "Motore whisper-server non ancora scaricato".to_string())?;

        let llm_port = allocate_port()?;
        let mut llm_cmd = Command::new(&llama_bin);
        llm_cmd
            .arg("-m")
            .arg(self.model_path(llm_model))
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(llm_port.to_string())
            .arg("-c")
            .arg(profile.llm_params.ctx_size.to_string())
            .arg("-t")
            .arg(hw.cpu_cores.max(2).to_string())
            .arg("-ngl")
            .arg(if matches!(hw.accelerator.as_str(), "cuda" | "metal" | "vulkan") {
                profile.llm_params.gpu_layers.to_string()
            } else {
                "0".to_string()
            })
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if profile.llm_params.flash_attn {
            llm_cmd.arg("-fa");
        }
        hide_window(&mut llm_cmd);
        let llm_child = llm_cmd
            .spawn()
            .map_err(|e| format!("Impossibile avviare llama-server: {e}"))?;

        let stt_port = allocate_port()?;
        let mut stt_cmd = Command::new(&whisper_bin);
        stt_cmd
            .arg("-m")
            .arg(self.model_path(stt_model))
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(stt_port.to_string())
            .arg("-t")
            .arg((hw.cpu_cores / 2).max(2).to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        hide_window(&mut stt_cmd);
        let stt_child = match stt_cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let mut tmp = llm_child;
                let _ = tmp.kill();
                let _ = tmp.wait();
                return Err(format!("Impossibile avviare whisper-server: {e}"));
            }
        };

        self.llm = Some(WorkerProcess {
            child: llm_child,
            port: llm_port,
            model_id: llm_model.id.clone(),
        });
        self.stt = Some(WorkerProcess {
            child: stt_child,
            port: stt_port,
            model_id: stt_model.id.clone(),
        });

        if let Err(e) = wait_health(llm_port, "/health", Duration::from_secs(30)) {
            self.unload();
            return Err(format!("llama-server non pronto: {e}"));
        }
        if let Err(e) = wait_health(stt_port, "/", Duration::from_secs(20)) {
            self.unload();
            return Err(format!("whisper-server non pronto: {e}"));
        }

        self.loaded_profile = Some(guard.effective_profile.clone());
        self.last_guard = Some(guard.clone());
        self.touch();
        Ok(guard)
    }

    pub fn proxy_chat(&mut self, mut body: Value, manifest: &Manifest) -> Result<Value, (u16, String)> {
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

        let url = format!("http://127.0.0.1:{}/v1/chat/completions", llm.port);
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout_read(Duration::from_secs(60))
            .build();
        let resp = agent
            .post(&url)
            .set("Content-Type", "application/json")
            .send_json(body)
            .map_err(|e| (502, format!("Errore llama-server: {e}")))?;
        resp.into_json::<Value>()
            .map_err(|e| (502, format!("Risposta JSON non valida da llama-server: {e}")))
    }

    pub fn proxy_transcribe(
        &mut self,
        wav: &[u8],
        language: Option<&str>,
        manifest: &Manifest,
    ) -> Result<Value, (u16, String)> {
        self.touch();
        let speech_wav = match vad::filter_wav(wav, &manifest.defaults.vad) {
            VadOutcome::Silence => {
                return Ok(json!({ "text": "", "language": language.unwrap_or(""), "vad_skipped": true }));
            }
            VadOutcome::Speech { wav: trimmed, .. } => trimmed,
        };

        let Some(ref stt) = self.stt else {
            return Err((503, "Motore trascrizione locale non caricato.".into()));
        };

        let boundary = "----KatydidAudioBoundary948271";
        let mut payload = Vec::with_capacity(speech_wav.len() + 512);
        payload.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
            )
            .as_bytes(),
        );
        payload.extend_from_slice(&speech_wav);
        payload.extend_from_slice(b"\r\n");
        payload.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"response_format\"\r\n\r\nverbose_json\r\n")
                .as_bytes(),
        );
        if let Some(lang) = language.filter(|l| !l.is_empty() && *l != "auto") {
            let short = lang.split('-').next().unwrap_or(lang);
            payload.extend_from_slice(
                format!("--{boundary}\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\n{short}\r\n")
                    .as_bytes(),
            );
        }
        payload.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

        let url = format!("http://127.0.0.1:{}/inference", stt.port);
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout_read(Duration::from_secs(30))
            .build();
        let resp = agent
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
            .and_then(|v| v.as_str())
            .or(language)
            .unwrap_or("")
            .to_string();
        Ok(json!({ "text": text, "language": detected }))
    }
}

impl Drop for WorkerManager {
    fn drop(&mut self) {
        self.unload();
    }
}

fn allocate_port() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind port failed: {e}"))?;
    listener
        .local_addr()
        .map(|a| a.port())
        .map_err(|e| format!("local_addr failed: {e}"))
}

fn wait_health(port: u16, path: &str, timeout: Duration) -> Result<(), String> {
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

fn find_file_recursive(dir: &Path, filename: &str) -> Option<PathBuf> {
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

fn hide_window(cmd: &mut Command) {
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
