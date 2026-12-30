use crate::downloader::{self, DownloadProgress};
use crate::hardware::{self, HardwareInfo};
use crate::manifest::Manifest;
use crate::vad::{self, VadAudio};
use crate::worker::{ChatJob, SttPriority, SttQueue, WorkerManager};
use serde_json::{json, Value};
use std::io::{self, Cursor, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;
use tiny_http::{HTTPVersion, Header, Method, Request, Response, Server, StatusCode};

const STT_MAX_WAIT: Duration = Duration::from_secs(15);

pub struct AppState {
    pub manifest: Manifest,
    pub manifest_source: String,
    pub data_dir: PathBuf,
    pub selected_profile: Mutex<String>,
    pub workers: Mutex<WorkerManager>,
    pub download: Arc<Mutex<DownloadProgress>>,
    pub downloading: AtomicBool,
    pub updating_engine: AtomicBool,
    pub shutdown: AtomicBool,
    pub token: String,
    pub stt_queue: SttQueue,
    pub chats: AtomicUsize,
    pub dub: crate::dub::DubManager,
    pub captions: crate::dub::captions::Captions,
}

impl AppState {
    pub fn new(data_dir: PathBuf, allow_remote: bool) -> Arc<Self> {
        let (manifest, source) = Manifest::load(&data_dir, allow_remote);
        let hw = hardware::detect(&manifest);
        let default_profile = hw.recommended_profile.clone();
        let token = new_token();
        Arc::new(Self {
            manifest,
            manifest_source: source.to_string(),
            workers: Mutex::new(WorkerManager::new(data_dir.clone())),
            dub: crate::dub::DubManager::new(&data_dir),
            captions: crate::dub::captions::Captions::new(&data_dir),
            data_dir,
            selected_profile: Mutex::new(default_profile),
            download: Arc::new(Mutex::new(DownloadProgress::default())),
            downloading: AtomicBool::new(false),
            updating_engine: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
            token,
            stt_queue: SttQueue::new(),
            chats: AtomicUsize::new(0),
        })
    }

    pub fn desk(&self, captions: bool) -> &crate::dub::DubManager {
        if captions { &self.captions.jobs } else { &self.dub }
    }

    fn publish_token(&self) {
        if let Err(e) = write_token_file(&self.data_dir, &self.token) {
            eprintln!("katydid-sidecar: cannot write the access token: {e}");
        }
    }

    pub fn hardware_now(&self) -> HardwareInfo {
        hardware::detect(&self.manifest)
    }

    pub fn readiness(&self) -> (bool, Option<String>) {
        let selected = self.selected_profile.lock().unwrap().clone();
        let Some(profile) = self.manifest.profile(&selected) else {
            return (false, Some(format!("Unknown profile {selected}")));
        };
        let download = self.download.lock().unwrap().clone();
        let Ok(workers) = self.workers.try_lock() else {
            return (true, None);
        };
        if workers.profile_ready(profile, &self.manifest) && workers.runtime_binary("llama.cpp", &self.manifest).is_some() {
            return (true, None);
        }
        let problem = match download.stage.as_str() {
            "failed" => format!(
                "The models for {} could not be downloaded: {}",
                profile.name_en,
                download.error.unwrap_or_default()
            ),
            "downloading" | "resolving" | "verifying" | "extracting" => {
                format!("The models for {} are still downloading ({:.0}%)", profile.name_en, download.percent)
            }
            _ => format!("The models for {} are not downloaded yet", profile.name_en),
        };
        (false, Some(problem))
    }

    pub fn status_json(&self) -> Value {
        let (ready, problem) = self.readiness();
        let hw = self.hardware_now();
        let selected = self.selected_profile.lock().unwrap().clone();
        let workers = self.workers.lock().unwrap();
        let download = self.download.lock().unwrap().clone();
        let profiles: Vec<Value> = self
            .manifest
            .profiles
            .iter()
            .map(|p| {
                json!({
                    "id": p.id,
                    "name": p.name,
                    "name_en": p.name_en,
                    "hardware_hint": p.hardware_hint,
                    "hardware_hint_en": p.hardware_hint_en,
                    "description": p.description,
                    "description_en": p.description_en,
                    "stt_model": p.stt_model,
                    "llm_model": p.llm_model,
                    "tts_model": p.tts_model,
                    "estimated_ram_mb": p.estimated_ram_mb,
                    "installed": workers.profile_ready(p, &self.manifest),
                    "recommended": p.id == hw.recommended_profile,
                    "selected": p.id == selected,
                    "loaded": workers.loaded_profile.as_deref() == Some(p.id.as_str()),
                })
            })
            .collect();
        let guard = hardware::guard_profile(&selected, &hw, &self.manifest);
        json!({
            "service": "katydid-sidecar",
            "version": env!("CARGO_PKG_VERSION"),
            "manifest_version": self.manifest.manifest_version,
            "manifest_source": self.manifest_source,
            "hardware": hw,
            "selected_profile": selected,
            "loaded_profile": workers.loaded_profile,
            "loaded_llm": workers.llm.as_ref().map(|w| w.model_id.as_str()),
            "loaded_stt": workers.stt.as_ref().map(|w| w.model_id()),
            "loaded_tts": workers.tts.as_ref().map(|w| w.model_id.as_str()),
            "tts_ready": workers.tts_ready(&self.manifest),
            "workers_running": workers.llm.is_some() && workers.stt.is_some(),
            "ready": ready,
            "problem": problem,
            "anti_swap": workers.last_guard.as_ref().unwrap_or(&guard),
            "download": download,
            "profiles": profiles,
        })
    }
}

pub fn run_server(port: u16, state: Arc<AppState>) -> Result<(), String> {
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr).map_err(|e| format!("Impossibile avviare HTTP su {addr}: {e}"))?;
    set_listener_nodelay(&listener);
    let server = Server::from_listener(listener, None).map_err(|e| format!("Impossibile avviare HTTP su {addr}: {e}"))?;
    state.publish_token();
    eprintln!("katydid-sidecar listening on http://{addr}");

    while !state.shutdown.load(Ordering::Relaxed) {
        let req = match server.recv_timeout(std::time::Duration::from_millis(250)) {
            Ok(Some(r)) => r,
            Ok(None) => continue,
            Err(_) => break,
        };
        let st = Arc::clone(&state);
        thread::spawn(move || handle_request(req, st));
    }
    state.workers.lock().unwrap().unload();
    Ok(())
}

pub fn handle_request(mut req: Request, state: Arc<AppState>) {
    let url = req.url().split('?').next().unwrap_or(req.url()).to_string();
    let method = req.method().clone();

    if let Err((code, msg)) = authorize(&req, &url, &state.token) {
        let text = serde_json::to_string(&json!({ "error": { "message": msg } })).unwrap_or_else(|_| "{}".into());
        let mut response = Response::from_string(text).with_status_code(StatusCode(code));
        if let Ok(h) = Header::from_bytes(&b"Content-Type"[..], &b"application/json; charset=utf-8"[..]) {
            response.add_header(h);
        }
        let _ = req.respond(response);
        return;
    }

    if method == Method::Post && url == "/v1/audio/speech" {
        let body = read_json(&mut req);
        let stream = body.get("stream").and_then(|v| v.as_bool()).unwrap_or(false);
        let hw = state.hardware_now();
        let job = state.workers.lock().unwrap().prepare_speech(&body, &state.manifest, &hw);
        if stream {
            let job = match job {
                Ok(j) => j,
                Err((code, msg)) => {
                    respond_json_error(req, code, msg);
                    return;
                }
            };
            if let Err((req_opt, code, msg)) = stream_speech(req, job) {
                if let Some(req) = req_opt {
                    respond_json_error(req, code, msg);
                }
            }
            return;
        }
        match job.and_then(|job| crate::tts::synthesize(&job)) {
            Ok((bytes, mime)) => {
                let mut response = Response::from_data(bytes).with_status_code(StatusCode(200));
                if let Ok(h) = Header::from_bytes(&b"Content-Type"[..], mime.as_bytes()) {
                    response.add_header(h);
                }
                let _ = req.respond(response);
                return;
            }
            Err((code, msg)) => {
                respond_json_error(req, code, msg);
                return;
            }
        }
    }

    if method == Method::Post && url == "/v1/chat/completions" {
        let body = read_json(&mut req);
        let stream = body.get("stream").and_then(|v| v.as_bool()).unwrap_or(false);
        let job = state.workers.lock().unwrap().prepare_chat(body, &state.manifest);
        state.chats.fetch_add(1, Ordering::SeqCst);
        if stream {
            match job.and_then(ChatJob::run_stream) {
                Ok(reader) => {
                    let guard = ChatStreamReader {
                        inner: reader,
                        state: Arc::clone(&state),
                    };
                    respond_sse(req, guard);
                    return;
                }
                Err((code, msg)) => {
                    state.chats.fetch_sub(1, Ordering::SeqCst);
                    respond_json_error(req, code, msg);
                    return;
                }
            }
        }
        let reply = job.and_then(ChatJob::run);
        state.chats.fetch_sub(1, Ordering::SeqCst);
        let result = match reply {
            Ok(v) => (200, v),
            Err((code, msg)) => (code, json!({ "error": { "message": msg } })),
        };
        respond_json(req, result.0, result.1);
        return;
    }

    let result: (u16, Value) = match (method, url.as_str()) {
        (Method::Get, "/v1/katydid/health") | (Method::Get, "/health") => {
            let (ready, problem) = state.readiness();
            (
                200,
                json!({
                    "ok": true,
                    "ready": ready,
                    "problem": problem,
                    "service": "katydid-sidecar",
                    "version": env!("CARGO_PKG_VERSION"),
                }),
            )
        }
        (Method::Get, "/v1/katydid/hardware") => (200, serde_json::to_value(state.hardware_now()).unwrap()),
        (Method::Get, "/v1/katydid/status") => (200, state.status_json()),
        (Method::Get, "/v1/katydid/profiles") => (200, state.status_json()["profiles"].clone()),
        (Method::Get, "/v1/katydid/voices") => (200, crate::worker::voices_catalog()),
        (Method::Get, "/v1/katydid/download/progress") => {
            (200, serde_json::to_value(state.download.lock().unwrap().clone()).unwrap())
        }
        (Method::Get, "/v1/models") if state.readiness().1.is_some() => {
            let (_, problem) = state.readiness();
            (503, json!({ "error": { "message": problem, "code": "models_not_installed" } }))
        }
        (Method::Get, "/v1/models") => {
            let data: Vec<Value> = state
                .manifest
                .models
                .iter()
                .map(|m| {
                    json!({
                        "id": m.id,
                        "object": "model",
                        "owned_by": "katydid-local",
                        "kind": m.kind,
                        "input_modalities": if m.kind == "stt" { json!(["audio"]) } else { json!(["text"]) },
                        "output_modalities": ["text"],
                    })
                })
                .collect();
            (200, json!({ "object": "list", "data": data }))
        }
        (Method::Post, "/v1/katydid/profile") => {
            let body = read_json(&mut req);
            let id = body
                .get("profile")
                .and_then(|v| v.as_str())
                .unwrap_or("auto")
                .to_string();
            let resolved = if id == "auto" {
                state.hardware_now().recommended_profile
            } else {
                id
            };
            if state.manifest.profile(&resolved).is_some() {
                *state.selected_profile.lock().unwrap() = resolved.clone();
                (200, json!({ "ok": true, "selected_profile": resolved }))
            } else {
                (400, json!({ "error": format!("Profilo sconosciuto: {resolved}") }))
            }
        }
        (Method::Post, "/v1/katydid/download") => {
            let body = read_json(&mut req);
            let profile_id = body
                .get("profile")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| state.selected_profile.lock().unwrap().clone());
            start_profile_download(Arc::clone(&state), profile_id)
        }
        (Method::Post, "/v1/katydid/load") => {
            let body = read_json(&mut req);
            let requested = body
                .get("profile")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| state.selected_profile.lock().unwrap().clone());
            let hw = state.hardware_now();
            let mut workers = state.workers.lock().unwrap();
            match workers.load_profile(&requested, &state.manifest, &hw) {
                Ok(guard) => (200, json!({ "ok": true, "guard": guard })),
                Err(msg) => (503, json!({ "ok": false, "error": msg })),
            }
        }
        (Method::Post, "/v1/katydid/keepalive") => {
            let loaded = state.workers.try_lock().map(|mut w| w.keep_alive()).unwrap_or(true);
            (200, json!({ "ok": true, "loaded": loaded }))
        }
        (Method::Post, "/v1/katydid/unload") => {
            let released = state.workers.lock().unwrap().unload();
            (200, json!({ "ok": true, "released": released }))
        }
        (Method::Get, "/v1/katydid/dub") => (200, state.dub.list(&state)),
        (Method::Post, path) if path == "/v1/katydid/dub" || path.starts_with("/v1/katydid/dub/") => {
            let body = read_json(&mut req);
            crate::dub::handle(&state, path.trim_start_matches("/v1/katydid/dub"), &body)
        }
        (Method::Get, "/v1/katydid/captions") => (200, crate::dub::captions::status(&state)),
        (Method::Post, path) if path.starts_with("/v1/katydid/captions/") => {
            let mut raw = Vec::new();
            let _ = req.as_reader().read_to_end(&mut raw);
            crate::dub::captions::handle(&state, path.trim_start_matches("/v1/katydid/captions"), &raw)
        }
        (Method::Post, "/v1/katydid/shutdown") => {
            state.captions.jobs.stop_all();
            state.dub.stop_all();
            state.workers.lock().unwrap().unload();
            state.shutdown.store(true, Ordering::Relaxed);
            (200, json!({ "ok": true }))
        }
        (Method::Post, "/v1/audio/transcriptions") => {
            let ct = header(&req, "Content-Type").unwrap_or("").to_string();
            let vad_header = header(&req, "X-Katydid-VAD").map(|v| v.trim().eq_ignore_ascii_case("off") || v.trim() == "0" || v.trim().eq_ignore_ascii_case("false")).unwrap_or(false);
            let prio_header = header(&req, "X-Katydid-Priority").map(|v| v.trim().eq_ignore_ascii_case("draft")).unwrap_or(false);
            let mut raw = Vec::new();
            let _ = req.as_reader().read_to_end(&mut raw);
            let parts = extract_audio_request(&ct, &raw);
            let skip_vad = vad_header || parts.skip_vad;
            let priority = if prio_header || parts.is_draft { SttPriority::Draft } else { SttPriority::Final };
            if parts.wav.is_empty() {
                (400, json!({ "error": { "message": "Nessun file audio ricevuto" } }))
            } else {
                match transcribe(&state, &parts.wav, parts.language.as_deref(), skip_vad, priority) {
                    Ok(v) => (200, v),
                    Err((code, msg)) => (code, json!({ "error": { "message": msg } })),
                }
            }
        }
        _ => (404, json!({ "error": "Endpoint non trovato" })),
    };

    respond_json(req, result.0, result.1);
}

fn respond_json(req: Request, code: u16, body: Value) {
    let text = serde_json::to_string(&body).unwrap_or_else(|_| "{}".into());
    let mut response = Response::from_string(text).with_status_code(StatusCode(code));
    if let Ok(h) = Header::from_bytes(&b"Content-Type"[..], &b"application/json; charset=utf-8"[..]) {
        response.add_header(h);
    }
    let _ = req.respond(response);
}

fn respond_json_error(req: Request, code: u16, msg: String) {
    respond_json(req, code, json!({ "error": { "message": msg } }));
}

fn respond_sse(req: Request, mut body: impl Read) {
    let chunked = *req.http_version() != HTTPVersion(1, 0);
    let mut out = req.into_writer();
    let framing = if chunked { "Transfer-Encoding: chunked" } else { "Connection: close" };
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nX-Accel-Buffering: no\r\n{framing}\r\n\r\n"
    );
    if out.write_all(head.as_bytes()).and_then(|_| out.flush()).is_err() {
        return;
    }
    let mut buf = [0u8; 16 * 1024];
    loop {
        let n = match body.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        let sent = if chunked {
            let mut chunk = Vec::with_capacity(n + 12);
            chunk.extend_from_slice(format!("{n:X}\r\n").as_bytes());
            chunk.extend_from_slice(&buf[..n]);
            chunk.extend_from_slice(b"\r\n");
            out.write_all(&chunk)
        } else {
            out.write_all(&buf[..n])
        };
        if sent.and_then(|_| out.flush()).is_err() {
            return;
        }
    }
    if chunked {
        let _ = out.write_all(b"0\r\n\r\n");
    }
    let _ = out.flush();
}

fn set_listener_nodelay(listener: &TcpListener) {
    #[cfg(unix)]
    {
        use std::os::unix::io::{AsRawFd, FromRawFd};
        let socket = std::mem::ManuallyDrop::new(unsafe { TcpStream::from_raw_fd(listener.as_raw_fd()) });
        let _ = socket.set_nodelay(true);
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::{AsRawSocket, FromRawSocket};
        let socket = std::mem::ManuallyDrop::new(unsafe { TcpStream::from_raw_socket(listener.as_raw_socket()) });
        let _ = socket.set_nodelay(true);
    }
}

struct ChatStreamReader {
    inner: Box<dyn Read + Send>,
    state: Arc<AppState>,
}

impl Read for ChatStreamReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf)
    }
}

impl Drop for ChatStreamReader {
    fn drop(&mut self) {
        self.state.chats.fetch_sub(1, Ordering::SeqCst);
    }
}

struct ChannelReader {
    rx: mpsc::Receiver<Vec<u8>>,
    cur: Cursor<Vec<u8>>,
}

impl ChannelReader {
    fn new(rx: mpsc::Receiver<Vec<u8>>) -> Self {
        Self { rx, cur: Cursor::new(Vec::new()) }
    }
}

impl Read for ChannelReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let n = self.cur.read(buf)?;
            if n > 0 {
                return Ok(n);
            }
            match self.rx.recv() {
                Ok(chunk) => self.cur = Cursor::new(chunk),
                Err(_) => return Ok(0),
            }
        }
    }
}

fn sse_audio_event(pcm: &[u8]) -> Vec<u8> {
    let b64 = crate::tts::encode_base64(pcm);
    format!("data: {{\"audio\":\"{b64}\"}}\n\n").into_bytes()
}

fn stream_speech(req: Request, job: crate::tts::SpeechJob) -> Result<(), (Option<Request>, u16, String)> {
    let clauses = crate::tts::split_speech_clauses(&job.text);
    if clauses.is_empty() {
        return Err((Some(req), 400, "Testo vuoto per sintesi vocale".into()));
    }
    let mut first_job = job.clone();
    first_job.text = clauses[0].clone();
    let first_pcm = match crate::tts::synthesize_pcm(&first_job) {
        Ok(pcm) => pcm,
        Err((code, msg)) => return Err((Some(req), code, msg)),
    };
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(4);
    let _ = tx.send(sse_audio_event(&first_pcm));
    let rest = clauses[1..].to_vec();
    if rest.is_empty() {
        let _ = tx.send(b"data: {\"type\":\"speech.audio.done\"}\n\n".to_vec());
    } else {
        thread::spawn(move || {
            for clause in rest {
                let mut next_job = job.clone();
                next_job.text = clause;
                let Ok(pcm) = crate::tts::synthesize_pcm(&next_job) else {
                    break;
                };
                if tx.send(sse_audio_event(&pcm)).is_err() {
                    return;
                }
            }
            let _ = tx.send(b"data: {\"type\":\"speech.audio.done\"}\n\n".to_vec());
        });
    }
    respond_sse(req, ChannelReader::new(rx));
    Ok(())
}

fn transcribe(
    state: &AppState,
    wav: &[u8],
    language: Option<&str>,
    skip_vad: bool,
    priority: SttPriority,
) -> Result<Value, (u16, String)> {
    if skip_vad {
        return state.stt_queue.run_prioritized(priority, STT_MAX_WAIT, || {
            let call = state.workers.lock().unwrap().prepare_transcribe()?;
            if let Some((rate, samples)) = vad::decode_pcm16(wav) {
                call.run_pcm(rate, &samples, Some(wav), language)
            } else {
                call.run(wav, language)
            }
        });
    }
    match vad::filter_audio(wav, &state.manifest.defaults.vad) {
        VadAudio::Silence => Ok(json!({ "text": "", "language": language.unwrap_or(""), "vad_skipped": true })),
        VadAudio::Passthrough => state.stt_queue.run_prioritized(priority, STT_MAX_WAIT, || {
            let call = state.workers.lock().unwrap().prepare_transcribe()?;
            call.run(wav, language)
        }),
        VadAudio::Pcm { sample_rate, samples, trimmed, .. } => {
            state.stt_queue.run_prioritized(priority, STT_MAX_WAIT, || {
                let call = state.workers.lock().unwrap().prepare_transcribe()?;
                call.run_pcm(sample_rate, &samples, (!trimmed).then_some(wav), language)
            })
        }
    }
}

pub fn start_engine_update(state: Arc<AppState>) {
    let hw = state.hardware_now();
    if !state.workers.lock().unwrap_or_else(|e| e.into_inner()).lacks_gpu_engine(&state.manifest, &hw) {
        return;
    }
    let Some((rt, target)) = state.manifest.runtime_target("llama.cpp", &hw.os, &hw.arch, &hw.accelerator) else { return };
    if !target.url.contains("vulkan") || target.sha256.is_empty() || state.updating_engine.swap(true, Ordering::SeqCst) {
        return;
    }
    let runtimes = state.data_dir.join("runtimes");
    let dir = runtimes.join("llama.cpp").join(format!("{}-gpu", rt.version));
    let fresh = runtimes.join("llama-gpu.new");
    let (url, sha) = (target.url.clone(), target.sha256.clone());
    let archive = runtimes.join(url.rsplit('/').next().unwrap_or("llama-gpu.zip"));
    thread::spawn(move || {
        let progress = Arc::new(Mutex::new(DownloadProgress::default()));
        let _ = std::fs::remove_dir_all(&fresh);
        let done = downloader::download_file(&url, &archive, &sha, false, 0, "llama.cpp (GPU)", &progress)
            .and_then(|_| downloader::extract_archive(&archive, &fresh))
            .and_then(|_| std::fs::rename(&fresh, &dir).map_err(|e| e.to_string()));
        if let Err(e) = done {
            eprintln!("katydid-sidecar: the GPU engine was not installed: {e}");
        }
        state.updating_engine.store(false, Ordering::SeqCst);
    });
}

pub fn start_profile_download(state: Arc<AppState>, profile_id: String) -> (u16, Value) {
    let resolved = if profile_id == "auto" {
        state.hardware_now().recommended_profile
    } else {
        profile_id
    };
    let Some(profile) = state.manifest.profile(&resolved).cloned() else {
        return (400, json!({ "error": format!("Profilo non valido: {resolved}") }));
    };
    if state.downloading.swap(true, Ordering::SeqCst) {
        return (202, json!({ "ok": true, "already_running": true }));
    }

    *state.selected_profile.lock().unwrap() = resolved.clone();
    let hw = state.hardware_now();
    let st = Arc::clone(&state);
    thread::spawn(move || {
        enum DownloadJob {
            Direct {
                label: String,
                url: String,
                dest: PathBuf,
                sha: String,
                verify_etag: bool,
                size: u64,
                extract_to: Option<PathBuf>,
            },
            GitHubRuntime {
                label: String,
                engine: String,
                repo: String,
                version: String,
                asset_name: String,
                match_tokens: Vec<String>,
                fallback_tokens: Vec<String>,
                sha: String,
                extract_to: PathBuf,
            },
        }

        let mut tasks: Vec<DownloadJob> = Vec::new();
        let models_dir = st.data_dir.join("models");
        let runtimes_dir = st.data_dir.join("runtimes");
        let mut needed_engines: Vec<String> = vec!["llama.cpp".to_string()];

        let already_installed = {
            let w = st.workers.lock().unwrap();
            let stt_ok = st
                .manifest
                .model(&profile.stt_model)
                .map(|m| w.model_installed(m))
                .unwrap_or(false);
            let llm_ok = st
                .manifest
                .model(&profile.llm_model)
                .map(|m| w.model_installed(m))
                .unwrap_or(false);
            let tts_ok = profile.tts_model.is_empty()
                || st
                    .manifest
                    .model(&profile.tts_model)
                    .map(|m| w.model_installed(m))
                    .unwrap_or(false);
            (stt_ok, llm_ok, tts_ok)
        };

        if let Some(stt) = st.manifest.model(&profile.stt_model) {
            if !needed_engines.iter().any(|e| e == &stt.engine) {
                needed_engines.push(stt.engine.clone());
            }
            if !already_installed.0 {
                let extract_to = if stt.extract_dir.is_empty() {
                    None
                } else {
                    Some(models_dir.join(&stt.extract_dir))
                };
                tasks.push(DownloadJob::Direct {
                    label: stt.display_name.clone(),
                    url: stt.url.clone(),
                    dest: models_dir.join(&stt.filename),
                    sha: stt.sha256.clone(),
                    verify_etag: stt.verify_hf_etag,
                    size: stt.size_bytes,
                    extract_to,
                });
            }
        }
        if let Some(llm) = st.manifest.model(&profile.llm_model) {
            if !already_installed.1 {
                tasks.push(DownloadJob::Direct {
                    label: llm.display_name.clone(),
                    url: llm.url.clone(),
                    dest: models_dir.join(&llm.filename),
                    sha: llm.sha256.clone(),
                    verify_etag: llm.verify_hf_etag,
                    size: llm.size_bytes,
                    extract_to: None,
                });
            }
        }
        if !profile.tts_model.is_empty() {
            if let Some(tts) = st.manifest.model(&profile.tts_model) {
                let shares_sherpa = tts.engine == "kokoro" && needed_engines.iter().any(|e| e == "parakeet");
                if !shares_sherpa && !needed_engines.iter().any(|e| e == &tts.engine) {
                    needed_engines.push(tts.engine.clone());
                }
                if !already_installed.2 {
                    let extract_to = if tts.extract_dir.is_empty() {
                        None
                    } else {
                        Some(models_dir.join(&tts.extract_dir))
                    };
                    tasks.push(DownloadJob::Direct {
                        label: tts.display_name.clone(),
                        url: tts.url.clone(),
                        dest: models_dir.join(&tts.filename),
                        sha: tts.sha256.clone(),
                        verify_etag: tts.verify_hf_etag,
                        size: tts.size_bytes,
                        extract_to,
                    });
                }
            }
        }
        for extra in crate::worker::profile_extra_tts_models(&profile, &st.manifest) {
            if st.workers.lock().unwrap().model_installed(extra) {
                continue;
            }
            tasks.push(DownloadJob::Direct {
                label: extra.display_name.clone(),
                url: extra.url.clone(),
                dest: models_dir.join(&extra.filename),
                sha: extra.sha256.clone(),
                verify_etag: extra.verify_hf_etag,
                size: extra.size_bytes,
                extract_to: Some(models_dir.join(&extra.extract_dir)),
            });
        }
        for engine in &needed_engines {
            let has_bin = st
                .workers
                .lock()
                .unwrap()
                .runtime_binary(engine, &st.manifest)
                .is_some();
            if has_bin {
                continue;
            }
            if let Some((rt, target)) = st.manifest.runtime_target(engine, &hw.os, &hw.arch, &hw.accelerator) {
                let extract_dir = runtime_extract_dir(&runtimes_dir, engine, &rt.version);
                if !target.url.is_empty() {
                    let archive_name = target
                        .url
                        .rsplit('/')
                        .next()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("runtime.zip");
                    tasks.push(DownloadJob::Direct {
                        label: format!("{engine} ({})", hw.accelerator),
                        url: target.url.clone(),
                        dest: runtimes_dir.join(archive_name),
                        sha: target.sha256.clone(),
                        verify_etag: false,
                        size: 0,
                        extract_to: Some(extract_dir),
                    });
                } else if !rt.github_repo.is_empty() {
                    tasks.push(DownloadJob::GitHubRuntime {
                        label: format!("{engine} ({})", hw.accelerator),
                        engine: engine.clone(),
                        repo: rt.github_repo.clone(),
                        version: rt.version.clone(),
                        asset_name: target.asset_name.clone(),
                        match_tokens: target.asset_match.clone(),
                        fallback_tokens: target.asset_fallback.clone(),
                        sha: target.sha256.clone(),
                        extract_to: extract_dir,
                    });
                }
            }
        }

        let count = tasks.len();
        {
            let mut p = st.download.lock().unwrap();
            *p = DownloadProgress {
                stage: if count == 0 { "ready".into() } else { "downloading".into() },
                profile_id: Some(profile.id.clone()),
                item_count: count,
                percent: if count == 0 { 100.0 } else { 0.0 },
                ..Default::default()
            };
        }

        let mut failed: Option<String> = None;
        for (idx, job) in tasks.into_iter().enumerate() {
            match job {
                DownloadJob::Direct {
                    label,
                    url,
                    dest,
                    sha,
                    verify_etag,
                    size,
                    extract_to,
                } => {
                    {
                        let mut p = st.download.lock().unwrap();
                        p.item_index = idx + 1;
                        p.current_item = Some(label.clone());
                    }
                    if let Err(e) = downloader::download_file(&url, &dest, &sha, verify_etag, size, &label, &st.download) {
                        failed = Some(e);
                        break;
                    }
                    if let Some(dir) = extract_to {
                        {
                            let mut p = st.download.lock().unwrap();
                            p.stage = "extracting".into();
                        }
                        if let Err(e) = downloader::extract_archive(&dest, &dir) {
                            failed = Some(e);
                            break;
                        }
                    }
                }
                DownloadJob::GitHubRuntime {
                    label,
                    engine,
                    repo,
                    version,
                    asset_name,
                    match_tokens,
                    fallback_tokens,
                    sha,
                    extract_to,
                } => {
                    {
                        let mut p = st.download.lock().unwrap();
                        p.item_index = idx + 1;
                        p.current_item = Some(label.clone());
                        p.stage = "resolving".into();
                    }
                    let asset = match downloader::resolve_github_asset(&repo, &version, &asset_name, &match_tokens, &fallback_tokens) {
                        Ok(res) => res,
                        Err(e) => {
                            failed = Some(e);
                            break;
                        }
                    };
                    let sha = match downloader::expected_runtime_sha(&sha, asset.sha256.as_deref(), &asset.name) {
                        Ok(h) => h,
                        Err(e) => {
                            failed = Some(e);
                            break;
                        }
                    };
                    let url = asset.url;
                    let dest = runtimes_dir.join(format!("{engine}-{}", asset.name));
                    if let Err(e) = downloader::download_file(&url, &dest, &sha, false, 0, &label, &st.download) {
                        failed = Some(e);
                        break;
                    }
                    {
                        let mut p = st.download.lock().unwrap();
                        p.stage = "extracting".into();
                    }
                    if let Err(e) = downloader::extract_archive(&dest, &extract_to) {
                        failed = Some(e);
                        break;
                    }
                }
            }
        }

        {
            let mut p = st.download.lock().unwrap();
            if let Some(err) = failed {
                p.stage = "failed".into();
                p.error = Some(err);
            } else {
                p.stage = "ready".into();
                p.percent = 100.0;
                p.error = None;
            }
        }
        st.downloading.store(false, Ordering::SeqCst);
    });

    (202, json!({ "ok": true, "profile": resolved }))
}

pub const TOKEN_FILE: &str = "sidecar.token";

fn new_token() -> String {
    let mut buf = [0u8; 32];
    getrandom::fill(&mut buf).expect("the OS random generator must be available");
    hex::encode(buf)
}

pub fn write_token_file(data_dir: &Path, token: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let path = data_dir.join(TOKEN_FILE);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    use std::io::Write;
    f.write_all(token.as_bytes())
}

fn header<'a>(req: &'a Request, name: &'static str) -> Option<&'a str> {
    req.headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
}

pub fn authorize(req: &Request, path: &str, token: &str) -> Result<(), (u16, String)> {
    check_access(
        header(req, "Origin"),
        header(req, "Host"),
        header(req, "Authorization"),
        path,
        token,
    )
}

pub fn check_access(
    origin: Option<&str>,
    host: Option<&str>,
    authorization: Option<&str>,
    path: &str,
    token: &str,
) -> Result<(), (u16, String)> {
    if origin.is_some() {
        return Err((403, "Requests from web pages are not allowed".into()));
    }
    if let Some(h) = host {
        if !is_loopback_host(h) {
            return Err((403, "Host not allowed".into()));
        }
    }
    if path == "/health" || path == "/v1/katydid/health" {
        return Ok(());
    }
    let given = authorization
        .and_then(|a| a.trim().strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or("");
    if token.is_empty() || !constant_time_eq(given.as_bytes(), token.as_bytes()) {
        return Err((401, "Missing or wrong access token".into()));
    }
    Ok(())
}

fn is_loopback_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    let name = if let Some(rest) = h.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        h.rsplit_once(':').map(|(n, _)| n).unwrap_or(&h)
    };
    matches!(name, "127.0.0.1" | "localhost" | "::1")
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn runtime_extract_dir(runtimes_dir: &Path, engine: &str, version: &str) -> PathBuf {
    let root = runtimes_dir.join(engine);
    if version.is_empty() || version == "latest" {
        root
    } else {
        root.join(version)
    }
}

fn read_json(req: &mut Request) -> Value {
    let mut s = String::new();
    let _ = req.as_reader().read_to_string(&mut s);
    serde_json::from_str(&s).unwrap_or_else(|_| json!({}))
}

struct AudioRequest {
    wav: Vec<u8>,
    language: Option<String>,
    skip_vad: bool,
    is_draft: bool,
}

fn extract_audio_request(content_type: &str, body: &[u8]) -> AudioRequest {
    let Some(boundary) = content_type
        .split(';')
        .map(str::trim)
        .find_map(|p| p.strip_prefix("boundary="))
        .map(|b| b.trim_matches('"'))
    else {
        return AudioRequest { wav: body.to_vec(), language: None, skip_vad: false, is_draft: false };
    };

    let marker = format!("--{boundary}").into_bytes();
    let mut wav = Vec::new();
    let mut language = None;
    let mut skip_vad = false;
    let mut is_draft = false;

    let mut pos = 0usize;
    while let Some(start) = find_subslice(&body[pos..], &marker) {
        let part_start = pos + start + marker.len();
        if part_start + 2 > body.len() || &body[part_start..part_start + 2] == b"--" {
            break;
        }
        let header_start = if body[part_start..].starts_with(b"\r\n") {
            part_start + 2
        } else {
            part_start
        };
        let Some(next) = find_subslice(&body[header_start..], &marker) else {
            break;
        };
        let part = &body[header_start..header_start + next];
        let part = part.strip_suffix(b"\r\n").unwrap_or(part);
        if let Some(sep) = find_subslice(part, b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&part[..sep]);
            let data = &part[sep + 4..];
            let field = form_field_name(&headers);
            if field.as_deref() == Some("file") {
                wav = data.to_vec();
            } else if field.as_deref() == Some("language") {
                let lang = String::from_utf8_lossy(data).trim().to_string();
                if !lang.is_empty() {
                    language = Some(lang);
                }
            } else if field.as_deref() == Some("vad") {
                let v = String::from_utf8_lossy(data);
                skip_vad = matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false");
            } else if field.as_deref() == Some("priority") {
                is_draft = String::from_utf8_lossy(data).trim().eq_ignore_ascii_case("draft");
            }
        }
        pos = header_start + next;
    }

    AudioRequest { wav, language, skip_vad, is_draft }
}

#[cfg(test)]
pub fn extract_audio_payload(content_type: &str, body: &[u8]) -> (Vec<u8>, Option<String>) {
    let req = extract_audio_request(content_type, body);
    (req.wav, req.language)
}

fn form_field_name(headers: &str) -> Option<String> {
    let line = headers
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("content-disposition:"))?;
    line.split(';').map(str::trim).find_map(|p| {
        let (key, value) = p.split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case("name")
            .then(|| value.trim().trim_matches('"').to_string())
    })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multipart_audio_and_language() {
        let body = concat!(
            "--TESTB\r\n",
            "Content-Disposition: form-data; name=\"language\"\r\n\r\n",
            "it\r\n",
            "--TESTB\r\n",
            "Content-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\n",
            "Content-Type: audio/wav\r\n\r\n",
            "RIFFDATA\r\n",
            "--TESTB--\r\n"
        );
        let (wav, lang) = extract_audio_payload("multipart/form-data; boundary=TESTB", body.as_bytes());
        assert_eq!(wav, b"RIFFDATA");
        assert_eq!(lang.as_deref(), Some("it"));
    }

    #[test]
    fn parses_multipart_from_dotnet_without_quotes() {
        let body = concat!(
            "--b1\r\n",
            "Content-Type: audio/wav\r\n",
            "Content-Disposition: form-data; name=file; filename=audio.wav; filename*=utf-8''audio.wav\r\n\r\n",
            "RIFFDATA\r\n",
            "--b1\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n",
            "Content-Disposition: form-data; name=language\r\n\r\n",
            "en\r\n",
            "--b1--\r\n"
        );
        let (wav, lang) = extract_audio_payload("multipart/form-data; boundary=\"b1\"", body.as_bytes());
        assert_eq!(wav, b"RIFFDATA");
        assert_eq!(lang.as_deref(), Some("en"));
    }

    #[test]
    fn local_server_requires_token_and_rejects_web_pages() {
        let t = "f".repeat(64);
        let bearer = format!("Bearer {t}");
        let ok = |o, h, a, p| check_access(o, h, a, p, &t).map_err(|e| e.0);
        assert_eq!(ok(None, Some("127.0.0.1:8787"), Some(bearer.as_str()), "/v1/katydid/shutdown"), Ok(()));
        assert_eq!(ok(None, Some("localhost:8787"), Some(bearer.as_str()), "/v1/audio/speech"), Ok(()));
        assert_eq!(ok(None, Some("[::1]:8787"), Some(bearer.as_str()), "/v1/katydid/load"), Ok(()));
        assert_eq!(ok(None, Some("127.0.0.1:8787"), None, "/v1/katydid/health"), Ok(()));
        assert_eq!(ok(None, Some("127.0.0.1:8787"), None, "/v1/katydid/shutdown"), Err(401));
        assert_eq!(ok(None, Some("127.0.0.1:8787"), Some("Bearer nope"), "/v1/katydid/download"), Err(401));
        assert_eq!(ok(None, Some("127.0.0.1:8787"), Some(t.as_str()), "/v1/katydid/load"), Err(401));
        assert_eq!(ok(Some("https://evil.example"), Some("127.0.0.1:8787"), Some(bearer.as_str()), "/v1/katydid/shutdown"), Err(403));
        assert_eq!(ok(Some("null"), Some("127.0.0.1:8787"), None, "/v1/katydid/health"), Err(403));
        assert_eq!(ok(None, Some("evil.example:8787"), Some(bearer.as_str()), "/v1/katydid/status"), Err(403));
        assert_eq!(check_access(None, None, Some("Bearer "), "/v1/katydid/status", "").map_err(|e| e.0), Err(401));
    }

    #[cfg(unix)]
    #[test]
    fn token_file_is_private_and_fresh() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("katydid-tok-{}", std::process::id()));
        let a = AppState::new(dir.clone(), false);
        let path = dir.join(TOKEN_FILE);
        a.publish_token();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), a.token);
        assert_eq!(a.token.len(), 64);
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let b = AppState::new(dir.clone(), false);
        assert_ne!(a.token, b.token);
        b.publish_token();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), b.token);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_sidecar_on_the_same_port_keeps_the_first_token() {
        let dir = std::env::temp_dir().join(format!("katydid-two-{}", std::process::id()));
        let path = dir.join(TOKEN_FILE);
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let first = AppState::new(dir.clone(), false);
        let running = Arc::clone(&first);
        let server = thread::spawn(move || run_server(port, running));
        for _ in 0..100 {
            if std::fs::read_to_string(&path).is_ok_and(|t| t == first.token) {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(run_server(port, AppState::new(dir.clone(), false)).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), first.token);
        first.shutdown.store(true, Ordering::Relaxed);
        server.join().unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn slow_notes_do_not_block_status_and_transcription() {
        use std::io::{Read, Write};
        let dir = std::env::temp_dir().join(format!("katydid-slow-{}", std::process::id()));
        let state = AppState::new(dir.clone(), false);
        let llm = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let llm_port = llm.local_addr().unwrap().port();
        let (asked, got) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let fake = thread::spawn(move || {
            let (mut s, _) = llm.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            asked.send(()).unwrap();
            let _ = released.recv_timeout(Duration::from_secs(20));
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
        });
        state.workers.lock().unwrap().llm = Some(crate::worker::WorkerProcess {
            child: std::process::Command::new(std::env::current_exe().unwrap())
                .arg("--list")
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap(),
            port: llm_port,
            model_id: "fake".into(),
        });
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let running = Arc::clone(&state);
        let server = thread::spawn(move || run_server(port, running));
        let base = format!("http://127.0.0.1:{port}");
        let bearer = format!("Bearer {}", state.token);
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build();
        for _ in 0..100 {
            if agent.get(&format!("{base}/health")).call().is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let chat = {
            let (agent, base, bearer) = (agent.clone(), base.clone(), bearer.clone());
            thread::spawn(move || {
                agent
                    .post(&format!("{base}/v1/chat/completions"))
                    .set("Authorization", &bearer)
                    .send_json(json!({ "messages": [] }))
                    .is_ok()
            })
        };
        got.recv_timeout(Duration::from_secs(10)).unwrap();
        let quick = ureq::AgentBuilder::new().timeout(Duration::from_secs(5)).build();
        let status = quick.get(&format!("{base}/v1/katydid/status")).set("Authorization", &bearer).call();
        assert_eq!(status.unwrap().status(), 200);
        let samples: Vec<f32> = (0..16000).map(|i| (i as f32 * 0.17).sin() * 0.4).collect();
        let heard = quick
            .post(&format!("{base}/v1/audio/transcriptions"))
            .set("Authorization", &bearer)
            .set("Content-Type", "audio/wav")
            .send_bytes(&crate::tts::encode_wav_i16(&samples, 16000));
        assert!(matches!(heard, Err(ureq::Error::Status(503, _))), "answers without waiting for the notes");
        assert!(!chat.is_finished());
        release.send(()).unwrap();
        assert!(chat.join().unwrap());
        fake.join().unwrap();
        state.shutdown.store(true, Ordering::Relaxed);
        server.join().unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn late_transcriptions_are_dropped() {
        let q = SttQueue::new();
        assert_eq!(q.run(Duration::from_secs(5), || Ok(1)), Ok(1));
        thread::scope(|scope| {
            let (started, wait) = std::sync::mpsc::channel();
            let q = &q;
            scope.spawn(move || {
                q.run(Duration::from_secs(5), || {
                    started.send(()).unwrap();
                    thread::sleep(Duration::from_millis(300));
                    Ok(())
                })
            });
            wait.recv().unwrap();
            let late: Result<(), (u16, String)> = q.run(Duration::from_millis(50), || panic!("must not run"));
            assert_eq!(late.unwrap_err().0, 503);
        });
    }

    #[test]
    fn reports_missing_models_instead_of_ok() {
        let dir = std::env::temp_dir().join(format!("katydid-ready-{}", std::process::id()));
        let state = AppState::new(dir.clone(), false);
        let (ready, problem) = state.readiness();
        assert!(!ready);
        assert!(problem.unwrap().contains("not downloaded"));
        {
            let mut d = state.download.lock().unwrap();
            d.stage = "failed".into();
            d.error = Some("no TLS".into());
        }
        assert!(state.readiness().1.unwrap().contains("no TLS"));
        let st = state.status_json();
        assert_eq!(st["ready"], false);
        assert!(st["problem"].as_str().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn status_contains_profiles_and_hardware() {
        let dir = std::env::temp_dir().join(format!("katydid-srv-{}", std::process::id()));
        let state = AppState::new(dir.clone(), false);
        let st = state.status_json();
        assert_eq!(st["service"], "katydid-sidecar");
        assert_eq!(st["profiles"].as_array().unwrap().len(), 3);
        assert!(st["hardware"]["total_ram_mb"].as_u64().unwrap() > 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stt_queue_prioritizes_final_and_supersedes_old_drafts() {
        let q = SttQueue::new();
        thread::scope(|scope| {
            let (started, locked) = std::sync::mpsc::channel();
            let (release, released) = std::sync::mpsc::channel();
            let qref = &q;
            scope.spawn(move || {
                qref.run(Duration::from_secs(5), || {
                    started.send(()).unwrap();
                    released.recv_timeout(Duration::from_secs(5)).unwrap();
                    Ok(())
                })
            });
            locked.recv().unwrap();

            let (d1_tx, d1_rx) = std::sync::mpsc::channel();
            scope.spawn(move || {
                d1_tx.send(qref.run_prioritized(SttPriority::Draft, Duration::from_secs(5), || Ok("d1"))).unwrap();
            });
            thread::sleep(Duration::from_millis(25));

            let (d2_tx, d2_rx) = std::sync::mpsc::channel();
            scope.spawn(move || {
                d2_tx.send(qref.run_prioritized(SttPriority::Draft, Duration::from_secs(5), || Ok("d2"))).unwrap();
            });
            assert_eq!(d1_rx.recv_timeout(Duration::from_secs(2)).unwrap().unwrap_err().0, 503);

            let (f_tx, f_rx) = std::sync::mpsc::channel();
            scope.spawn(move || {
                f_tx.send(qref.run_prioritized(SttPriority::Final, Duration::from_secs(5), || Ok("final"))).unwrap();
            });
            assert_eq!(d2_rx.recv_timeout(Duration::from_secs(2)).unwrap().unwrap_err().0, 503);

            release.send(()).unwrap();
            assert_eq!(f_rx.recv_timeout(Duration::from_secs(2)).unwrap().unwrap(), "final");
        });
    }

    #[test]
    fn extract_audio_request_reads_vad_and_priority() {
        let body = concat!(
            "--B\r\n",
            "Content-Disposition: form-data; name=\"vad\"\r\n\r\noff\r\n",
            "--B\r\n",
            "Content-Disposition: form-data; name=\"priority\"\r\n\r\ndraft\r\n",
            "--B\r\n",
            "Content-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\n\r\n",
            "RIFFDATA\r\n",
            "--B--\r\n"
        );
        let req = extract_audio_request("multipart/form-data; boundary=B", body.as_bytes());
        assert_eq!(req.wav, b"RIFFDATA");
        assert!(req.skip_vad);
        assert!(req.is_draft);
    }

    struct FakeLlm {
        state: Arc<AppState>,
        dir: PathBuf,
        base: String,
        bearer: String,
        fake: thread::JoinHandle<()>,
        server: thread::JoinHandle<Result<(), String>>,
    }

    fn start_with_fake_llm(name: &str, reply: impl FnOnce(std::net::TcpStream) + Send + 'static) -> FakeLlm {
        use std::io::Read;
        let dir = std::env::temp_dir().join(format!("katydid-{name}-{}", std::process::id()));
        let state = AppState::new(dir.clone(), false);
        let llm = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let llm_port = llm.local_addr().unwrap().port();
        let fake = thread::spawn(move || {
            let (mut s, _) = llm.accept().unwrap();
            let mut req_buf = Vec::new();
            let mut tmp = [0u8; 1024];
            while let Ok(n) = s.read(&mut tmp) {
                if n == 0 {
                    break;
                }
                req_buf.extend_from_slice(&tmp[..n]);
                let text = String::from_utf8_lossy(&req_buf);
                if let Some((hdr, body)) = text.split_once("\r\n\r\n") {
                    let len = hdr
                        .lines()
                        .find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.trim().parse::<usize>().ok()))
                        .unwrap_or(0);
                    if body.len() >= len {
                        break;
                    }
                }
            }
            reply(s);
        });
        state.workers.lock().unwrap().llm = Some(crate::worker::WorkerProcess {
            child: std::process::Command::new(std::env::current_exe().unwrap())
                .arg("--list")
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap(),
            port: llm_port,
            model_id: "fake".into(),
        });
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let running = Arc::clone(&state);
        let server = thread::spawn(move || run_server(port, running));
        let base = format!("http://127.0.0.1:{port}");
        let bearer = format!("Bearer {}", state.token);
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build();
        for _ in 0..100 {
            if agent.get(&format!("{base}/health")).call().is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        FakeLlm { state, dir, base, bearer, fake, server }
    }

    impl FakeLlm {
        fn finish(self) {
            self.fake.join().unwrap();
            for _ in 0..50 {
                if self.state.chats.load(Ordering::SeqCst) == 0 {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(self.state.chats.load(Ordering::SeqCst), 0);
            self.state.shutdown.store(true, Ordering::Relaxed);
            self.server.join().unwrap().unwrap();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn chat_completions_streams_sse_from_llm() {
        use std::io::Write;
        let fake = start_with_fake_llm("sse", |mut s| {
            let sse = concat!(
                "HTTP/1.1 200 OK\r\n",
                "Content-Type: text/event-stream\r\n",
                "Connection: close\r\n\r\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"Ciao\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\" mondo\"},\"finish_reason\":\"stop\"}]}\n\n",
                "data: [DONE]\n\n"
            );
            let _ = s.write_all(sse.as_bytes());
            let _ = s.flush();
            let _ = s.shutdown(std::net::Shutdown::Write);
            thread::sleep(Duration::from_millis(50));
        });
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build();
        let resp = agent
            .post(&format!("{}/v1/chat/completions", fake.base))
            .set("Authorization", &fake.bearer)
            .send_json(json!({ "stream": true, "messages": [{ "role": "user", "content": "hi" }] }))
            .unwrap();
        assert!(resp.content_type().contains("text/event-stream"));
        let text = resp.into_string().unwrap();
        assert!(text.contains("\"Ciao\"") && text.contains("[DONE]"));
        fake.finish();
    }

    #[test]
    fn accepted_connections_send_small_writes_at_once() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        set_listener_nodelay(&listener);
        let _client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (accepted, _) = listener.accept().unwrap();
        assert!(accepted.nodelay().unwrap());
    }

    #[test]
    fn speech_stream_sends_each_clause_when_it_is_ready() {
        use std::io::Read;
        use std::time::Instant;
        let server = Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let serving = thread::spawn(move || {
            let req = server.recv().unwrap();
            let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(4);
            thread::spawn(move || {
                let _ = tx.send(sse_audio_event(&[1u8; 3000]));
                thread::sleep(Duration::from_millis(300));
                let _ = tx.send(b"data: {\"type\":\"speech.audio.done\"}\n\n".to_vec());
            });
            respond_sse(req, ChannelReader::new(rx));
        });
        let started = Instant::now();
        let resp = ureq::post(&format!("http://127.0.0.1:{port}/v1/audio/speech")).call().unwrap();
        assert!(resp.content_type().contains("text/event-stream"));
        let mut reader = resp.into_reader();
        let mut text = String::new();
        let mut buf = [0u8; 4096];
        let mut first = None;
        loop {
            let n = reader.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            text.push_str(&String::from_utf8_lossy(&buf[..n]));
            if first.is_none() && text.contains("\n\n") {
                first = Some(started.elapsed());
            }
        }
        let first = first.unwrap();
        assert!(first < Duration::from_millis(200), "first clause after {first:?}");
        assert!(text.starts_with("data: {\"audio\":\"") && text.ends_with("speech.audio.done\"}\n\n"));
        serving.join().unwrap();
    }

    #[test]
    fn chat_stream_forwards_each_event_as_the_llm_writes_it() {
        use std::io::{Read, Write};
        use std::time::Instant;
        const EVENTS: usize = 6;
        const GAP: Duration = Duration::from_millis(150);
        let upstream_done = Arc::new(AtomicBool::new(false));
        let done = Arc::clone(&upstream_done);
        let fake = start_with_fake_llm("sse-live", move |mut s| {
            let _ = s.set_nodelay(true);
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n");
            for i in 0..EVENTS {
                let event = format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"w{i} \"}}}}]}}\n\n");
                let _ = write!(s, "{:X}\r\n{event}\r\n", event.len());
                let _ = s.flush();
                thread::sleep(GAP);
            }
            let event = "data: [DONE]\n\n";
            let _ = write!(s, "{:X}\r\n{event}\r\n0\r\n\r\n", event.len());
            let _ = s.flush();
            done.store(true, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(50));
        });
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build();
        let started = Instant::now();
        let resp = agent
            .post(&format!("{}/v1/chat/completions", fake.base))
            .set("Authorization", &fake.bearer)
            .send_json(json!({ "stream": true, "messages": [{ "role": "user", "content": "hi" }] }))
            .unwrap();
        let mut reader = resp.into_reader();
        let mut text = String::new();
        let mut arrivals = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = reader.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            text.push_str(&String::from_utf8_lossy(&buf[..n]));
            while arrivals.len() < text.matches("\n\n").count() {
                arrivals.push((started.elapsed(), upstream_done.load(Ordering::SeqCst)));
            }
        }
        eprintln!(
            "time to first event {:?}, events at {:?}, total {:?}",
            arrivals[0].0,
            arrivals.iter().map(|a| a.0).collect::<Vec<_>>(),
            started.elapsed()
        );
        assert_eq!(arrivals.len(), EVENTS + 1);
        assert!(text.contains("\"w0 \"") && text.ends_with("data: [DONE]\n\n"));
        assert!(!arrivals[0].1, "the first event waited for the whole answer");
        assert!(arrivals[0].0 < GAP, "first event after {:?}", arrivals[0].0);
        for (i, (at, _)) in arrivals.iter().enumerate().take(EVENTS).skip(1) {
            let i = i as u32;
            assert!(*at >= GAP * i && *at < GAP * i + GAP, "event {i} at {at:?}");
        }
        fake.finish();
    }
}
