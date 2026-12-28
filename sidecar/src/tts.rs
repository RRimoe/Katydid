use crate::worker::{hide_window, resample_f32_to_pcm24k, vits_cli_args, wav_to_pcm24k, TtsBackend, TtsFamily};
use serde_json::{json, Value};
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

pub const WORKER_ARG: &str = "tts-worker";

#[cfg(target_os = "windows")]
pub const C_API_LIBRARY: &str = "sherpa-onnx-c-api.dll";
#[cfg(target_os = "macos")]
pub const C_API_LIBRARY: &str = "libsherpa-onnx-c-api.dylib";
#[cfg(all(unix, not(target_os = "macos")))]
pub const C_API_LIBRARY: &str = "libsherpa-onnx-c-api.so";

const READY_TIMEOUT: Duration = Duration::from_secs(180);
const GENERATE_TIMEOUT: Duration = Duration::from_secs(180);
const MAX_SAMPLES: usize = 24_000 * 60 * 20;
const MAX_WORKER_CRASHES: u32 = 2;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);
static ENGINE: Mutex<Engine> = Mutex::new(Engine::new());
static RELEASE_PENDING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug)]
pub struct SpeechJob {
    pub backend: TtsBackend,
    pub text: String,
    pub sid: u32,
    pub speed: f32,
    pub lang: Option<String>,
    pub wav: bool,
}

pub type SpeechResult = Result<(Vec<u8>, &'static str), (u16, String)>;

pub fn synthesize(job: &SpeechJob) -> SpeechResult {
    synthesize_inner(job)
}

pub fn synthesize_pcm(job: &SpeechJob) -> Result<Vec<u8>, (u16, String)> {
    let pcm_job = if job.wav {
        SpeechJob { wav: false, ..job.clone() }
    } else {
        job.clone()
    };
    synthesize_inner(&pcm_job).map(|(bytes, _)| bytes)
}

fn synthesize_inner(job: &SpeechJob) -> SpeechResult {
    let mut engine = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    if RELEASE_PENDING.swap(false, Ordering::SeqCst) {
        engine.worker = None;
    }
    let result = engine.synthesize(job);
    if RELEASE_PENDING.swap(false, Ordering::SeqCst) {
        engine.worker = None;
    }
    result
}

pub fn release() {
    match ENGINE.try_lock() {
        Ok(mut engine) => engine.worker = None,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner().worker = None,
        Err(std::sync::TryLockError::WouldBlock) => RELEASE_PENDING.store(true, Ordering::SeqCst),
    }
}

struct Engine {
    worker: Option<NativeWorker>,
    disabled_for: Option<String>,
    crashes: u32,
}

impl Engine {
    const fn new() -> Self {
        Self {
            worker: None,
            disabled_for: None,
            crashes: 0,
        }
    }

    fn synthesize(&mut self, job: &SpeechJob) -> SpeechResult {
        match self.native(job) {
            Some(Ok((rate, samples))) => {
                if job.wav {
                    Ok((encode_wav_i16(&samples, rate), "audio/wav"))
                } else if rate == 24_000 {
                    Ok((f32_to_pcm16_le(&samples), "audio/pcm"))
                } else {
                    Ok((resample_f32_to_pcm24k(&samples, rate), "audio/pcm"))
                }
            }
            Some(Err(e)) => {
                eprintln!("katydid-sidecar: persistent Kokoro worker unavailable ({e}), using sherpa-onnx-offline-tts");
                finish_wav(run_cli(job)?, job.wav)
            }
            None => finish_wav(run_cli(job)?, job.wav),
        }
    }

    fn native(&mut self, job: &SpeechJob) -> Option<Result<(u32, Vec<f32>), String>> {
        if native_disabled_by_env() {
            return None;
        }
        let key = native_key(&job.backend)?;
        if self.disabled_for.as_deref() == Some(key.as_str()) {
            return None;
        }
        if self.worker.as_ref().is_some_and(|w| w.key != key) {
            self.worker = None;
            self.crashes = 0;
        }
        if self.worker.is_none() {
            match NativeWorker::spawn(&job.backend, key.clone()) {
                Ok(w) => self.worker = Some(w),
                Err(e) => {
                    self.disabled_for = Some(key);
                    return Some(Err(e));
                }
            }
        }
        let worker = self.worker.as_mut()?;
        match worker.generate(job) {
            Ok((rate, samples)) => {
                self.crashes = 0;
                Some(Ok((rate, samples)))
            }
            Err(GenerateError::Rejected(e)) => Some(Err(e)),
            Err(GenerateError::Broken(e)) => {
                self.worker = None;
                self.crashes += 1;
                if self.crashes >= MAX_WORKER_CRASHES {
                    self.disabled_for = Some(key);
                }
                Some(Err(e))
            }
        }
    }
}

fn finish_wav(wav: Vec<u8>, as_wav: bool) -> SpeechResult {
    if as_wav {
        Ok((wav, "audio/wav"))
    } else {
        let pcm = wav_to_pcm24k(&wav).map_err(|e| (502, e))?;
        Ok((pcm, "audio/pcm"))
    }
}

pub fn f32_to_pcm16_le(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

pub fn split_speech_clauses(text: &str) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut raw = Vec::new();
    let mut cur = String::new();
    let mut chars = trimmed.chars().peekable();
    while let Some(c) = chars.next() {
        cur.push(c);
        let strong = matches!(c, '.' | '!' | '?' | ';' | '\n' | '。' | '！' | '？' | '；');
        let comma = matches!(c, ',' | '，') && cur.chars().count() >= 55;
        let tail_quote = chars.peek().is_some_and(|n| matches!(n, '"' | '\'' | '”' | '’' | ')'));
        if (strong || comma) && !tail_quote {
            if c == '.' && chars.peek().is_some_and(|n| n.is_ascii_digit()) {
                continue;
            }
            let part = cur.trim();
            if !part.is_empty() {
                raw.push(part.to_string());
            }
            cur.clear();
        }
    }
    let tail = cur.trim();
    if !tail.is_empty() {
        raw.push(tail.to_string());
    }
    if raw.len() <= 1 {
        return raw;
    }
    let mut out: Vec<String> = Vec::with_capacity(raw.len());
    for part in raw {
        if let Some(prev) = out.last_mut() {
            let short_prev = prev.chars().count() < 12;
            let short_part = part.chars().count() < 10;
            if short_prev || short_part {
                prev.push(' ');
                prev.push_str(&part);
                continue;
            }
        }
        out.push(part);
    }
    out
}

pub fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = *chunk.get(1).unwrap_or(&0) as usize;
        let b2 = *chunk.get(2).unwrap_or(&0) as usize;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(n >> 18) & 63] as char);
        out.push(TABLE[(n >> 12) & 63] as char);
        out.push(if chunk.len() > 1 { TABLE[(n >> 6) & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[n & 63] as char } else { '=' });
    }
    out
}

fn native_disabled_by_env() -> bool {
    std::env::var("KATYDID_TTS_NATIVE")
        .map(|v| matches!(v.trim(), "0" | "false" | "off"))
        .unwrap_or(false)
}

fn native_key(backend: &TtsBackend) -> Option<String> {
    if backend.family != TtsFamily::Kokoro {
        return None;
    }
    let library = backend.library.as_ref()?;
    Some(worker_args(backend, library).join("\u{1f}"))
}

pub fn worker_args(backend: &TtsBackend, library: &std::path::Path) -> Vec<String> {
    let mut args = vec![
        "--library".to_string(),
        library.display().to_string(),
        "--model".to_string(),
        backend.model.display().to_string(),
        "--voices".to_string(),
        backend.voices.display().to_string(),
        "--tokens".to_string(),
        backend.tokens.display().to_string(),
        "--data-dir".to_string(),
        backend.data_dir.display().to_string(),
        "--threads".to_string(),
        backend.threads.to_string(),
    ];
    if let Some(ref dict) = backend.dict_dir {
        args.push("--dict-dir".to_string());
        args.push(dict.display().to_string());
    }
    if !backend.lexicons.is_empty() {
        args.push("--lexicon".to_string());
        args.push(join_lexicons(&backend.lexicons));
    }
    args
}

fn join_lexicons(lexicons: &[PathBuf]) -> String {
    lexicons
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(",")
}

fn run_cli(job: &SpeechJob) -> Result<Vec<u8>, (u16, String)> {
    let tts = &job.backend;
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let out_wav = std::env::temp_dir().join(format!("katydid-tts-{}-{seq}.wav", std::process::id()));

    let mut cmd = Command::new(&tts.binary);
    if tts.family == TtsFamily::Vits {
        cmd.args(vits_cli_args(tts, job.speed, &out_wav));
    } else {
        cmd.arg(format!("--kokoro-model={}", tts.model.display()))
            .arg(format!("--kokoro-voices={}", tts.voices.display()))
            .arg(format!("--kokoro-tokens={}", tts.tokens.display()))
            .arg(format!("--kokoro-data-dir={}", tts.data_dir.display()))
            .arg(format!("--sid={}", job.sid))
            .arg(format!("--kokoro-length-scale={:.3}", 1.0 / job.speed))
            .arg(format!("--num-threads={}", tts.threads))
            .arg(format!("--output-filename={}", out_wav.display()));
        if let Some(ref dict) = tts.dict_dir {
            cmd.arg(format!("--kokoro-dict-dir={}", dict.display()));
        }
        if !tts.lexicons.is_empty() {
            cmd.arg(format!("--kokoro-lexicon={}", join_lexicons(&tts.lexicons)));
        }
        if let Some(ref lang) = job.lang {
            cmd.arg(format!("--kokoro-lang={lang}"));
        }
    }
    cmd.arg(&job.text);
    hide_window(&mut cmd);
    let out = cmd.output();
    let wav = match out {
        Ok(o) if o.status.success() => fs::read(&out_wav).map_err(|e| (502, format!("Lettura WAV Kokoro fallita: {e}"))),
        Ok(o) => Err((502, format!("Kokoro TTS fallito: {}", String::from_utf8_lossy(&o.stderr).trim()))),
        Err(e) => Err((502, format!("Avvio sherpa-onnx-offline-tts fallito: {e}"))),
    };
    let _ = fs::remove_file(&out_wav);
    wav
}

enum GenerateError {
    Rejected(String),
    Broken(String),
}

#[derive(Debug, PartialEq)]
pub(crate) enum Message {
    Ready(u32),
    Audio(u32, Vec<f32>),
    Error(String),
}

struct NativeWorker {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Message>,
    key: String,
}

impl NativeWorker {
    fn spawn(backend: &TtsBackend, key: String) -> Result<Self, String> {
        let library = backend.library.as_ref().ok_or("libreria C API assente")?;
        let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
        let mut cmd = Command::new(exe);
        cmd.arg(WORKER_ARG)
            .args(worker_args(backend, library))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        hide_window(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| format!("avvio worker TTS fallito: {e}"))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("pipe worker TTS non disponibili".into());
        };
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            while let Some(msg) = read_message(&mut reader) {
                if tx.send(msg).is_err() {
                    break;
                }
            }
        });
        let worker = Self { child, stdin, rx, key };
        match worker.rx.recv_timeout(READY_TIMEOUT) {
            Ok(Message::Ready(_)) => Ok(worker),
            Ok(Message::Error(e)) => Err(e),
            Ok(Message::Audio(..)) => Err("risposta inattesa dal worker TTS".into()),
            Err(RecvTimeoutError::Timeout) => Err("timeout caricamento modello Kokoro".into()),
            Err(RecvTimeoutError::Disconnected) => Err("worker TTS terminato durante il caricamento".into()),
        }
    }

    fn generate(&mut self, job: &SpeechJob) -> Result<(u32, Vec<f32>), GenerateError> {
        let request = encode_request(&job.text, job.sid, job.speed, job.lang.as_deref());
        self.stdin
            .write_all(request.as_bytes())
            .and_then(|_| self.stdin.flush())
            .map_err(|e| GenerateError::Broken(format!("scrittura worker TTS fallita: {e}")))?;
        match self.rx.recv_timeout(GENERATE_TIMEOUT) {
            Ok(Message::Audio(rate, samples)) => Ok((rate, samples)),
            Ok(Message::Error(e)) => Err(GenerateError::Rejected(e)),
            Ok(Message::Ready(_)) => Err(GenerateError::Broken("risposta inattesa dal worker TTS".into())),
            Err(RecvTimeoutError::Timeout) => Err(GenerateError::Broken("timeout sintesi Kokoro".into())),
            Err(RecvTimeoutError::Disconnected) => Err(GenerateError::Broken("worker TTS terminato".into())),
        }
    }
}

impl Drop for NativeWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn encode_request(text: &str, sid: u32, speed: f32, lang: Option<&str>) -> String {
    let mut line = json!({ "text": text, "sid": sid, "speed": speed, "lang": lang }).to_string();
    line.push('\n');
    line
}

pub(crate) fn read_message<R: BufRead>(reader: &mut R) -> Option<Message> {
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let Some(rest) = line.trim_end().strip_prefix("KTTS ") else {
            continue;
        };
        let mut parts = rest.splitn(3, ' ');
        match parts.next() {
            Some("ready") => return Some(Message::Ready(parts.next()?.parse().ok()?)),
            Some("err") => {
                let msg = [parts.next(), parts.next()].into_iter().flatten().collect::<Vec<_>>().join(" ");
                return Some(Message::Error(msg));
            }
            Some("ok") => {
                let rate: u32 = parts.next()?.parse().ok()?;
                let n: usize = parts.next()?.parse().ok()?;
                if n > MAX_SAMPLES {
                    return None;
                }
                let mut bytes = vec![0u8; n * 4];
                reader.read_exact(&mut bytes).ok()?;
                let samples = bytes
                    .chunks_exact(4)
                    .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                    .collect();
                return Some(Message::Audio(rate, samples));
            }
            _ => continue,
        }
    }
}

pub(crate) fn write_audio<W: Write>(out: &mut W, rate: u32, samples: &[f32]) -> io::Result<()> {
    let mut buf = Vec::with_capacity(samples.len() * 4 + 32);
    buf.extend_from_slice(format!("KTTS ok {rate} {}\n", samples.len()).as_bytes());
    for s in samples {
        buf.extend_from_slice(&s.to_le_bytes());
    }
    out.write_all(&buf)?;
    out.flush()
}

pub(crate) fn write_error<W: Write>(out: &mut W, msg: &str) -> io::Result<()> {
    let flat = msg.replace(['\r', '\n'], " ");
    out.write_all(format!("KTTS err {flat}\n").as_bytes())?;
    out.flush()
}

pub fn encode_wav_i16(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        wav.extend_from_slice(&v.to_le_bytes());
    }
    wav
}

#[derive(Debug, Default, PartialEq)]
pub struct WorkerConfig {
    pub library: PathBuf,
    pub model: String,
    pub voices: String,
    pub tokens: String,
    pub data_dir: String,
    pub dict_dir: Option<String>,
    pub lexicon: Option<String>,
    pub threads: i32,
}

pub fn parse_worker_args(args: &[String]) -> Result<WorkerConfig, String> {
    let mut cfg = WorkerConfig {
        threads: 2,
        ..Default::default()
    };
    let mut library = None;
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let value = it.next().ok_or_else(|| format!("valore mancante per {flag}"))?.clone();
        match flag.as_str() {
            "--library" => library = Some(PathBuf::from(value)),
            "--model" => cfg.model = value,
            "--voices" => cfg.voices = value,
            "--tokens" => cfg.tokens = value,
            "--data-dir" => cfg.data_dir = value,
            "--dict-dir" => cfg.dict_dir = Some(value),
            "--lexicon" => cfg.lexicon = Some(value),
            "--threads" => cfg.threads = value.parse().map_err(|_| format!("--threads non valido: {value}"))?,
            other => return Err(format!("argomento sconosciuto: {other}")),
        }
    }
    cfg.library = library.ok_or("--library mancante")?;
    if cfg.model.is_empty() || cfg.voices.is_empty() || cfg.tokens.is_empty() || cfg.data_dir.is_empty() {
        return Err("--model, --voices, --tokens e --data-dir sono obbligatori".into());
    }
    Ok(cfg)
}

pub fn version_supported(version: &str) -> bool {
    version.trim().starts_with("1.13.")
}

pub fn run_worker(args: &[String]) -> i32 {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let tts = match parse_worker_args(args).and_then(|cfg| native::Tts::load(&cfg)) {
        Ok(t) => t,
        Err(e) => {
            let _ = write_error(&mut out, &e);
            return 1;
        }
    };
    if out
        .write_all(format!("KTTS ready {}\n", tts.sample_rate()).as_bytes())
        .and_then(|_| out.flush())
        .is_err()
    {
        return 1;
    }
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(req) => {
                let text = req.get("text").and_then(|v| v.as_str()).unwrap_or("");
                let sid = req.get("sid").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                let speed = req.get("speed").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
                let lang = req.get("lang").and_then(|v| v.as_str());
                tts.generate(text, sid, speed, lang)
                    .and_then(|(rate, samples)| write_audio(&mut out, rate, &samples).map_err(|e| e.to_string()))
                    .or_else(|e| write_error(&mut out, &e).map_err(|e| e.to_string()))
            }
            Err(e) => write_error(&mut out, &format!("richiesta non valida: {e}")).map_err(|e| e.to_string()),
        };
        if reply.is_err() {
            return 1;
        }
    }
    0
}

pub(crate) mod native {
    use super::{version_supported, WorkerConfig};
    use std::ffi::{c_char, c_void, CStr, CString};

    const POCKET_FRAMES_PER_SECOND: f64 = 12.5;

    #[repr(C)]
    struct VitsConfig {
        model: *const c_char,
        lexicon: *const c_char,
        tokens: *const c_char,
        data_dir: *const c_char,
        noise_scale: f32,
        noise_scale_w: f32,
        length_scale: f32,
        dict_dir: *const c_char,
    }

    #[repr(C)]
    struct MatchaConfig {
        acoustic_model: *const c_char,
        vocoder: *const c_char,
        lexicon: *const c_char,
        tokens: *const c_char,
        data_dir: *const c_char,
        noise_scale: f32,
        length_scale: f32,
        dict_dir: *const c_char,
    }

    #[repr(C)]
    struct KokoroConfig {
        model: *const c_char,
        voices: *const c_char,
        tokens: *const c_char,
        data_dir: *const c_char,
        length_scale: f32,
        dict_dir: *const c_char,
        lexicon: *const c_char,
        lang: *const c_char,
    }

    #[repr(C)]
    struct KittenConfig {
        model: *const c_char,
        voices: *const c_char,
        tokens: *const c_char,
        data_dir: *const c_char,
        length_scale: f32,
    }

    #[repr(C)]
    struct ZipvoiceConfig {
        tokens: *const c_char,
        encoder: *const c_char,
        decoder: *const c_char,
        vocoder: *const c_char,
        data_dir: *const c_char,
        lexicon: *const c_char,
        feat_scale: f32,
        t_shift: f32,
        target_rms: f32,
        guidance_scale: f32,
    }

    #[repr(C)]
    struct PocketConfig {
        lm_flow: *const c_char,
        lm_main: *const c_char,
        encoder: *const c_char,
        decoder: *const c_char,
        text_conditioner: *const c_char,
        vocab_json: *const c_char,
        token_scores_json: *const c_char,
        voice_embedding_cache_capacity: i32,
    }

    #[repr(C)]
    struct TtsConfig {
        vits: VitsConfig,
        num_threads: i32,
        debug: i32,
        provider: *const c_char,
        matcha: MatchaConfig,
        kokoro: KokoroConfig,
        kitten: KittenConfig,
        zipvoice: ZipvoiceConfig,
        pocket: PocketConfig,
        zeroed_tail: [u64; 512],
    }

    #[repr(C)]
    struct GenerationConfig {
        silence_scale: f32,
        speed: f32,
        sid: i32,
        reference_audio: *const f32,
        reference_audio_len: i32,
        reference_sample_rate: i32,
        reference_text: *const c_char,
        num_steps: i32,
        extra: *const c_char,
        zeroed_tail: [u64; 64],
    }

    #[repr(C)]
    struct GeneratedAudio {
        samples: *const f32,
        n: i32,
        sample_rate: i32,
    }

    type VersionFn = unsafe extern "C" fn() -> *const c_char;
    type CreateFn = unsafe extern "C" fn(*const TtsConfig) -> *const c_void;
    type DestroyFn = unsafe extern "C" fn(*const c_void);
    type SampleRateFn = unsafe extern "C" fn(*const c_void) -> i32;
    type GenerateFn = unsafe extern "C" fn(
        *const c_void,
        *const c_char,
        *const GenerationConfig,
        *const c_void,
        *mut c_void,
    ) -> *const GeneratedAudio;
    type DestroyAudioFn = unsafe extern "C" fn(*const GeneratedAudio);

    pub struct Tts {
        handle: *const c_void,
        sample_rate: i32,
        generate: GenerateFn,
        destroy_audio: DestroyAudioFn,
        destroy: DestroyFn,
    }

    impl Tts {
        pub fn load(cfg: &WorkerConfig) -> Result<Self, String> {
            if cfg.lexicon.as_deref().unwrap_or("").is_empty() {
                return Err("lexicon Kokoro mancante".into());
            }
            let model = cstr(&cfg.model)?;
            let voices = cstr(&cfg.voices)?;
            let tokens = cstr(&cfg.tokens)?;
            let data_dir = cstr(&cfg.data_dir)?;
            let dict_dir = cfg.dict_dir.as_deref().map(cstr).transpose()?;
            let lexicon = cfg.lexicon.as_deref().map(cstr).transpose()?;
            Self::open(&cfg.library, cfg.threads, |c| {
                c.kokoro.model = model.as_ptr();
                c.kokoro.voices = voices.as_ptr();
                c.kokoro.tokens = tokens.as_ptr();
                c.kokoro.data_dir = data_dir.as_ptr();
                c.kokoro.length_scale = 1.0;
                c.kokoro.dict_dir = dict_dir.as_ref().map_or(std::ptr::null(), |s| s.as_ptr());
                c.kokoro.lexicon = lexicon.as_ref().map_or(std::ptr::null(), |s| s.as_ptr());
            })
        }

        pub fn load_pocket(library: &std::path::Path, dir: &std::path::Path, threads: i32) -> Result<Self, String> {
            let file = |name: &str| cstr(&dir.join(name).to_string_lossy());
            let lm_flow = file("lm_flow.int8.onnx")?;
            let lm_main = file("lm_main.int8.onnx")?;
            let encoder = file("encoder.onnx")?;
            let decoder = file("decoder.int8.onnx")?;
            let text_conditioner = file("text_conditioner.onnx")?;
            let vocab = file("vocab.json")?;
            let scores = file("token_scores.json")?;
            Self::open(library, threads, |c| {
                c.pocket.lm_flow = lm_flow.as_ptr();
                c.pocket.lm_main = lm_main.as_ptr();
                c.pocket.encoder = encoder.as_ptr();
                c.pocket.decoder = decoder.as_ptr();
                c.pocket.text_conditioner = text_conditioner.as_ptr();
                c.pocket.vocab_json = vocab.as_ptr();
                c.pocket.token_scores_json = scores.as_ptr();
                c.pocket.voice_embedding_cache_capacity = 50;
            })
        }

        fn open(library: &std::path::Path, threads: i32, fill: impl FnOnce(&mut TtsConfig)) -> Result<Self, String> {
            let lib = sys::open_with_deps(library)?;
            unsafe {
                let version: VersionFn = std::mem::transmute(sys::symbol(lib, "SherpaOnnxGetVersionStr")?);
                let create: CreateFn = std::mem::transmute(sys::symbol(lib, "SherpaOnnxCreateOfflineTts")?);
                let destroy: DestroyFn = std::mem::transmute(sys::symbol(lib, "SherpaOnnxDestroyOfflineTts")?);
                let sample_rate: SampleRateFn = std::mem::transmute(sys::symbol(lib, "SherpaOnnxOfflineTtsSampleRate")?);
                let generate: GenerateFn =
                    std::mem::transmute(sys::symbol(lib, "SherpaOnnxOfflineTtsGenerateWithConfig")?);
                let destroy_audio: DestroyAudioFn =
                    std::mem::transmute(sys::symbol(lib, "SherpaOnnxDestroyOfflineTtsGeneratedAudio")?);

                let v = version();
                let v = if v.is_null() { String::new() } else { CStr::from_ptr(v).to_string_lossy().into_owned() };
                if !version_supported(&v) {
                    return Err(format!("sherpa-onnx C API {v} non supportata"));
                }
                let provider = cstr("cpu")?;
                let mut c: TtsConfig = std::mem::zeroed();
                c.num_threads = threads.max(1);
                c.provider = provider.as_ptr();
                fill(&mut c);

                let handle = create(&c);
                if handle.is_null() {
                    return Err("SherpaOnnxCreateOfflineTts ha restituito NULL".into());
                }
                Ok(Self {
                    handle,
                    sample_rate: sample_rate(handle),
                    generate,
                    destroy_audio,
                    destroy,
                })
            }
        }

        pub fn sample_rate(&self) -> i32 {
            self.sample_rate
        }

        pub fn generate(&self, text: &str, sid: i32, speed: f32, lang: Option<&str>) -> Result<(u32, Vec<f32>), String> {
            let text_c = cstr(text)?;
            let extra = lang
                .filter(|l| !l.trim().is_empty())
                .map(|l| cstr(&serde_json::json!({ "lang": l }).to_string()))
                .transpose()?;
            unsafe {
                let mut g: GenerationConfig = std::mem::zeroed();
                g.silence_scale = 0.2;
                g.speed = if speed > 0.0 { speed } else { 1.0 };
                g.sid = sid;
                g.extra = extra.as_ref().map_or(std::ptr::null(), |s| s.as_ptr());
                self.run(&text_c, &g)
            }
        }

        pub fn generate_like(&self, text: &str, voice: &[f32], voice_rate: u32, seed: i32, tail: f64, longest: f64) -> Result<(u32, Vec<f32>), String> {
            let text_c = cstr(text)?;
            let frames = (longest * POCKET_FRAMES_PER_SECOND).ceil() as i32;
            let extra = cstr(&serde_json::json!({ "seed": seed, "max_frames": frames, "frames_after_eos": (tail * POCKET_FRAMES_PER_SECOND).ceil() as i32, "max_reference_audio_len": 12.0 }).to_string())?;
            unsafe {
                let mut g: GenerationConfig = std::mem::zeroed();
                g.silence_scale = 1.0;
                g.speed = 1.0;
                g.num_steps = 5;
                g.reference_audio = voice.as_ptr();
                g.reference_audio_len = voice.len() as i32;
                g.reference_sample_rate = voice_rate as i32;
                g.extra = extra.as_ptr();
                self.run(&text_c, &g)
            }
        }

        unsafe fn run(&self, text_c: &CStr, g: &GenerationConfig) -> Result<(u32, Vec<f32>), String> {
            let audio = (self.generate)(self.handle, text_c.as_ptr(), g, std::ptr::null(), std::ptr::null_mut());
            if audio.is_null() {
                return Err("sintesi vocale fallita".into());
            }
            let a = &*audio;
            let result = if a.samples.is_null() || a.n <= 0 {
                Err("sintesi vocale vuota".to_string())
            } else {
                let samples = std::slice::from_raw_parts(a.samples, a.n as usize).to_vec();
                Ok((a.sample_rate.max(1) as u32, samples))
            };
            (self.destroy_audio)(audio);
            result
        }
    }

    #[repr(C)]
    struct SpeakerConfig {
        model: *const c_char,
        num_threads: i32,
        debug: i32,
        provider: *const c_char,
    }

    type SpeakerCreateFn = unsafe extern "C" fn(*const SpeakerConfig) -> *const c_void;
    type PairFn = unsafe extern "C" fn(*const c_void, *const c_void) -> *const f32;
    type StreamFn = unsafe extern "C" fn(*const c_void) -> *const c_void;
    type ReadyFn = unsafe extern "C" fn(*const c_void, *const c_void) -> i32;
    type AcceptFn = unsafe extern "C" fn(*const c_void, i32, *const f32, i32);
    type FreeVectorFn = unsafe extern "C" fn(*const f32);

    pub struct SpeakerEmbedder {
        handle: *const c_void,
        dim: usize,
        stream: StreamFn,
        accept: AcceptFn,
        end: DestroyFn,
        ready: ReadyFn,
        compute: PairFn,
        free_vector: FreeVectorFn,
        free_stream: DestroyFn,
        destroy: DestroyFn,
    }

    impl SpeakerEmbedder {
        pub fn load(library: &std::path::Path, model: &std::path::Path, threads: i32) -> Result<Self, String> {
            let lib = sys::open_with_deps(library)?;
            let model = cstr(&model.to_string_lossy())?;
            let provider = cstr("cpu")?;
            unsafe {
                let version: VersionFn = std::mem::transmute(sys::symbol(lib, "SherpaOnnxGetVersionStr")?);
                let v = CStr::from_ptr(version()).to_string_lossy().into_owned();
                if !version_supported(&v) {
                    return Err(format!("sherpa-onnx C API {v} non supportata"));
                }
                let create: SpeakerCreateFn = std::mem::transmute(sys::symbol(lib, "SherpaOnnxCreateSpeakerEmbeddingExtractor")?);
                let dim: SampleRateFn = std::mem::transmute(sys::symbol(lib, "SherpaOnnxSpeakerEmbeddingExtractorDim")?);
                let config = SpeakerConfig { model: model.as_ptr(), num_threads: threads.max(1), debug: 0, provider: provider.as_ptr() };
                let handle = create(&config);
                if handle.is_null() {
                    return Err("speaker model not loaded".into());
                }
                Ok(Self {
                    handle,
                    dim: dim(handle).max(0) as usize,
                    stream: std::mem::transmute(sys::symbol(lib, "SherpaOnnxSpeakerEmbeddingExtractorCreateStream")?),
                    accept: std::mem::transmute(sys::symbol(lib, "SherpaOnnxOnlineStreamAcceptWaveform")?),
                    end: std::mem::transmute(sys::symbol(lib, "SherpaOnnxOnlineStreamInputFinished")?),
                    ready: std::mem::transmute(sys::symbol(lib, "SherpaOnnxSpeakerEmbeddingExtractorIsReady")?),
                    compute: std::mem::transmute(sys::symbol(lib, "SherpaOnnxSpeakerEmbeddingExtractorComputeEmbedding")?),
                    free_vector: std::mem::transmute(sys::symbol(lib, "SherpaOnnxSpeakerEmbeddingExtractorDestroyEmbedding")?),
                    free_stream: std::mem::transmute(sys::symbol(lib, "SherpaOnnxDestroyOnlineStream")?),
                    destroy: std::mem::transmute(sys::symbol(lib, "SherpaOnnxDestroySpeakerEmbeddingExtractor")?),
                })
            }
        }

        pub fn embed(&self, samples: &[f32], rate: u32) -> Option<Vec<f32>> {
            unsafe {
                let stream = (self.stream)(self.handle);
                if stream.is_null() {
                    return None;
                }
                (self.accept)(stream, rate as i32, samples.as_ptr(), samples.len() as i32);
                (self.end)(stream);
                let mut out = None;
                if (self.ready)(self.handle, stream) != 0 {
                    let v = (self.compute)(self.handle, stream);
                    if !v.is_null() {
                        out = Some(std::slice::from_raw_parts(v, self.dim).to_vec());
                        (self.free_vector)(v);
                    }
                }
                (self.free_stream)(stream);
                out
            }
        }
    }

    impl Drop for SpeakerEmbedder {
        fn drop(&mut self) {
            unsafe { (self.destroy)(self.handle) }
        }
    }

    impl Drop for Tts {
        fn drop(&mut self) {
            unsafe { (self.destroy)(self.handle) }
        }
    }

    pub(crate) fn cstr(s: &str) -> Result<CString, String> {
        CString::new(s).map_err(|_| "stringa con byte NUL".to_string())
    }

    fn onnxruntime_name() -> &'static str {
        if cfg!(target_os = "windows") {
            "onnxruntime.dll"
        } else if cfg!(target_os = "macos") {
            "libonnxruntime.dylib"
        } else {
            "libonnxruntime.so"
        }
    }

    #[cfg(unix)]
    pub(crate) mod sys {
        use std::ffi::{c_char, c_int, c_void, CStr, CString};
        use std::os::unix::ffi::OsStrExt;
        use std::path::Path;

        #[cfg_attr(all(target_os = "linux", target_env = "gnu"), link(name = "dl"))]
        extern "C" {
            fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
            fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
            fn dlerror() -> *mut c_char;
        }

        const RTLD_NOW: c_int = 2;
        #[cfg(target_os = "macos")]
        const RTLD_GLOBAL: c_int = 8;
        #[cfg(not(target_os = "macos"))]
        const RTLD_GLOBAL: c_int = 0x100;

        pub type Library = *mut c_void;

        fn open(path: &Path) -> Result<Library, String> {
            let c = CString::new(path.as_os_str().as_bytes()).map_err(|_| "percorso non valido".to_string())?;
            unsafe {
                let h = dlopen(c.as_ptr(), RTLD_NOW | RTLD_GLOBAL);
                if h.is_null() {
                    let err = dlerror();
                    let msg = if err.is_null() { String::new() } else { CStr::from_ptr(err).to_string_lossy().into_owned() };
                    return Err(format!("dlopen {} fallito: {msg}", path.display()));
                }
                Ok(h)
            }
        }

        pub fn open_with_deps(path: &Path) -> Result<Library, String> {
            if let Some(dir) = path.parent() {
                let ort = dir.join(super::onnxruntime_name());
                if ort.exists() {
                    let _ = open(&ort);
                }
            }
            open(path)
        }

        pub fn symbol(lib: Library, name: &str) -> Result<*mut c_void, String> {
            let c = CString::new(name).map_err(|_| "nome simbolo non valido".to_string())?;
            let p = unsafe { dlsym(lib, c.as_ptr()) };
            if p.is_null() {
                Err(format!("simbolo {name} assente"))
            } else {
                Ok(p)
            }
        }
    }

    #[cfg(windows)]
    pub(crate) mod sys {
        use std::ffi::{c_char, c_void, CString};
        use std::os::windows::ffi::OsStrExt;
        use std::path::Path;

        #[link(name = "kernel32")]
        extern "system" {
            fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
            fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
            fn GetLastError() -> u32;
        }

        const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x0000_0008;

        pub type Library = *mut c_void;

        fn open(path: &Path) -> Result<Library, String> {
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
            let h = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
            if h.is_null() {
                let code = unsafe { GetLastError() };
                return Err(format!("LoadLibrary {} fallito: errore {code}", path.display()));
            }
            Ok(h)
        }

        pub fn open_with_deps(path: &Path) -> Result<Library, String> {
            if let Some(dir) = path.parent() {
                let ort = dir.join(super::onnxruntime_name());
                if ort.exists() {
                    let _ = open(&ort);
                }
            }
            open(path)
        }

        pub fn symbol(lib: Library, name: &str) -> Result<*mut c_void, String> {
            let c = CString::new(name).map_err(|_| "nome simbolo non valido".to_string())?;
            let p = unsafe { GetProcAddress(lib, c.as_ptr()) };
            if p.is_null() {
                Err(format!("simbolo {name} assente"))
            } else {
                Ok(p)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn backend(library: Option<&str>) -> TtsBackend {
        TtsBackend {
            family: TtsFamily::Kokoro,
            binary: PathBuf::from("/rt/bin/sherpa-onnx-offline-tts"),
            library: library.map(PathBuf::from),
            model: PathBuf::from("/m/model.onnx"),
            voices: PathBuf::from("/m/voices.bin"),
            tokens: PathBuf::from("/m/tokens.txt"),
            data_dir: PathBuf::from("/m/espeak-ng-data"),
            dict_dir: Some(PathBuf::from("/m/dict")),
            lexicons: vec![PathBuf::from("/m/lexicon-us-en.txt"), PathBuf::from("/m/lexicon-zh.txt")],
            model_id: "kokoro-multi-lang-v1_0".into(),
            threads: 4,
        }
    }

    #[test]
    fn worker_args_round_trip() {
        let b = backend(Some("/rt/lib/libsherpa-onnx-c-api.so"));
        let args = worker_args(&b, b.library.as_ref().unwrap());
        let cfg = parse_worker_args(&args).unwrap();
        assert_eq!(cfg.library, PathBuf::from("/rt/lib/libsherpa-onnx-c-api.so"));
        assert_eq!(cfg.model, "/m/model.onnx");
        assert_eq!(cfg.dict_dir.as_deref(), Some("/m/dict"));
        assert_eq!(cfg.lexicon.as_deref(), Some("/m/lexicon-us-en.txt,/m/lexicon-zh.txt"));
        assert_eq!(cfg.threads, 4);
    }

    #[test]
    fn worker_args_reject_missing_or_unknown() {
        assert!(parse_worker_args(&["--model".into(), "x".into()]).is_err());
        assert!(parse_worker_args(&["--bogus".into(), "x".into()]).is_err());
        assert!(parse_worker_args(&["--library".into()]).is_err());
    }

    #[test]
    fn native_key_needs_library_and_tracks_config() {
        assert!(native_key(&backend(None)).is_none());
        let mut vits = backend(Some("/a.so"));
        vits.family = TtsFamily::Vits;
        assert!(native_key(&vits).is_none());
        let a = native_key(&backend(Some("/a.so"))).unwrap();
        let mut other = backend(Some("/a.so"));
        other.threads = 2;
        assert_ne!(a, native_key(&other).unwrap());
        assert_eq!(a, native_key(&backend(Some("/a.so"))).unwrap());
    }

    #[test]
    fn protocol_round_trip_skips_noise() {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"some library log line\nKTTS ready 24000\n");
        write_audio(&mut buf, 24000, &[0.0, 0.5, -0.25]).unwrap();
        write_error(&mut buf, "bad\ninput").unwrap();
        let mut r = Cursor::new(buf);
        assert_eq!(read_message(&mut r), Some(Message::Ready(24000)));
        assert_eq!(read_message(&mut r), Some(Message::Audio(24000, vec![0.0, 0.5, -0.25])));
        assert_eq!(read_message(&mut r), Some(Message::Error("bad input".into())));
        assert_eq!(read_message(&mut r), None);
    }

    #[test]
    fn protocol_rejects_truncated_audio() {
        let mut r = Cursor::new(b"KTTS ok 24000 10\n\x00\x00".to_vec());
        assert_eq!(read_message(&mut r), None);
    }

    #[test]
    fn request_is_one_json_line() {
        let line = encode_request("Ciao\na tutti", 35, 1.25, Some("it"));
        assert!(line.ends_with('\n'));
        assert_eq!(line.matches('\n').count(), 1);
        let v: Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(v["text"], "Ciao\na tutti");
        assert_eq!(v["sid"], 35);
        assert_eq!(v["lang"], "it");
        let none = encode_request("hi", 3, 1.0, None);
        assert!(serde_json::from_str::<Value>(none.trim()).unwrap()["lang"].is_null());
    }

    #[test]
    fn wav_encoding_matches_pcm_path() {
        let wav = encode_wav_i16(&[0.0, 0.5, -1.0, 2.0], 24000);
        assert_eq!(&wav[0..4], b"RIFF");
        let pcm = wav_to_pcm24k(&wav).unwrap();
        let s: Vec<i16> = pcm.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(s, vec![0, 16384, -32767, 32767]);
    }

    #[test]
    fn only_pinned_c_api_versions_are_trusted() {
        assert!(version_supported("1.13.8"));
        assert!(!version_supported("2.0.3"));
        assert!(!version_supported("1.12.40"));
        assert!(!version_supported(""));
    }

    #[test]
    fn splits_long_speech_into_natural_clauses() {
        assert_eq!(split_speech_clauses("Ciao!"), vec!["Ciao!"]);
        assert_eq!(
            split_speech_clauses("Ciao a tutti! Come va oggi? Tutto molto bene."),
            vec!["Ciao a tutti!", "Come va oggi?", "Tutto molto bene."]
        );
        assert_eq!(
            split_speech_clauses("Il prezzo è 3.5 milioni di euro. Confermato."),
            vec!["Il prezzo è 3.5 milioni di euro.", "Confermato."]
        );
    }

    #[test]
    fn encodes_base64_and_f32_pcm16_cleanly() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(f32_to_pcm16_le(&[0.0, 0.5, -1.0]), vec![0, 0, 0, 64, 1, 128]);
    }
}
