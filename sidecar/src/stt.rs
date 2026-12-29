use crate::worker::hide_window;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

pub const WORKER_ARG: &str = "stt-worker";

const READY_TIMEOUT: Duration = Duration::from_secs(60);
const TRANSCRIBE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_SAMPLES: usize = 48_000 * 60 * 5;
const MAX_WORKER_CRASHES: u32 = 2;

static ENGINE: Mutex<Engine> = Mutex::new(Engine::new());
static RELEASE_PENDING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParakeetModel {
    pub library: PathBuf,
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub joiner: PathBuf,
    pub tokens: PathBuf,
    pub threads: usize,
}

struct Engine {
    worker: Option<NativeWorker>,
    disabled_for: Option<ParakeetModel>,
    crashes: u32,
}

pub fn warm(model: ParakeetModel) {
    RELEASE_PENDING.store(false, Ordering::SeqCst);
    thread::spawn(move || {
        with_engine(|e| {
            if let Err(e) = e.ready(&model) {
                eprintln!("katydid-sidecar: persistent Parakeet worker unavailable ({e})");
            }
        });
    });
}

pub fn transcribe(model: &ParakeetModel, samples: &[f32], sample_rate: u32) -> Result<String, String> {
    with_engine(|e| e.transcribe(model, samples, sample_rate))
}

pub fn release() {
    RELEASE_PENDING.store(true, Ordering::SeqCst);
    match ENGINE.try_lock() {
        Ok(mut engine) => {
            engine.worker = None;
            RELEASE_PENDING.store(false, Ordering::SeqCst);
        }
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner().worker = None,
        Err(std::sync::TryLockError::WouldBlock) => {}
    }
}

fn with_engine<T>(work: impl FnOnce(&mut Engine) -> T) -> T {
    let mut engine = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    let out = work(&mut engine);
    if RELEASE_PENDING.swap(false, Ordering::SeqCst) {
        engine.worker = None;
    }
    out
}

impl Engine {
    const fn new() -> Self {
        Self {
            worker: None,
            disabled_for: None,
            crashes: 0,
        }
    }

    fn ready(&mut self, model: &ParakeetModel) -> Result<&mut NativeWorker, String> {
        if self.disabled_for.as_ref() == Some(model) {
            return Err("worker Parakeet disattivato".into());
        }
        if self.worker.as_ref().is_some_and(|w| &w.model != model) {
            self.worker = None;
            self.crashes = 0;
        }
        if self.worker.is_none() {
            match NativeWorker::spawn(model) {
                Ok(w) => self.worker = Some(w),
                Err(e) => {
                    self.disabled_for = Some(model.clone());
                    return Err(e);
                }
            }
        }
        self.worker.as_mut().ok_or_else(|| "worker Parakeet assente".to_string())
    }

    fn transcribe(&mut self, model: &ParakeetModel, samples: &[f32], sample_rate: u32) -> Result<String, String> {
        match self.ready(model)?.transcribe(samples, sample_rate) {
            Ok(text) => {
                self.crashes = 0;
                Ok(text)
            }
            Err(e) => {
                self.worker = None;
                self.crashes += 1;
                if self.crashes >= MAX_WORKER_CRASHES {
                    self.disabled_for = Some(model.clone());
                }
                Err(e)
            }
        }
    }
}

#[derive(Debug, PartialEq)]
enum Message {
    Ready,
    Text(String),
    Error(String),
}

struct NativeWorker {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Message>,
    model: ParakeetModel,
}

impl NativeWorker {
    fn spawn(model: &ParakeetModel) -> Result<Self, String> {
        let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
        let mut cmd = Command::new(exe);
        cmd.arg(WORKER_ARG)
            .args(worker_args(model))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        hide_window(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| format!("avvio worker Parakeet fallito: {e}"))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("pipe worker Parakeet non disponibili".into());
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
        let worker = Self {
            child,
            stdin,
            rx,
            model: model.clone(),
        };
        match worker.rx.recv_timeout(READY_TIMEOUT) {
            Ok(Message::Ready) => Ok(worker),
            Ok(Message::Error(e)) => Err(e),
            Ok(Message::Text(_)) => Err("risposta inattesa dal worker Parakeet".into()),
            Err(RecvTimeoutError::Timeout) => Err("timeout caricamento modello Parakeet".into()),
            Err(RecvTimeoutError::Disconnected) => Err("worker Parakeet terminato durante il caricamento".into()),
        }
    }

    fn transcribe(&mut self, samples: &[f32], sample_rate: u32) -> Result<String, String> {
        write_request(&mut self.stdin, samples, sample_rate)
            .map_err(|e| format!("scrittura worker Parakeet fallita: {e}"))?;
        match self.rx.recv_timeout(TRANSCRIBE_TIMEOUT) {
            Ok(Message::Text(text)) => Ok(text),
            Ok(Message::Error(e)) => Err(e),
            Ok(Message::Ready) => Err("risposta inattesa dal worker Parakeet".into()),
            Err(RecvTimeoutError::Timeout) => Err("timeout trascrizione Parakeet".into()),
            Err(RecvTimeoutError::Disconnected) => Err("worker Parakeet terminato".into()),
        }
    }
}

impl Drop for NativeWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn write_request<W: Write>(out: &mut W, samples: &[f32], sample_rate: u32) -> io::Result<()> {
    let mut buf = Vec::with_capacity(samples.len() * 4 + 32);
    buf.extend_from_slice(format!("{sample_rate} {}\n", samples.len()).as_bytes());
    for s in samples {
        buf.extend_from_slice(&s.to_le_bytes());
    }
    out.write_all(&buf)?;
    out.flush()
}

fn read_request<R: BufRead>(reader: &mut R) -> Option<(u32, Vec<f32>)> {
    let mut line = String::new();
    if reader.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let (rate, n) = line.trim().split_once(' ')?;
    let n: usize = n.parse().ok()?;
    if n > MAX_SAMPLES {
        return None;
    }
    let mut bytes = vec![0u8; n * 4];
    reader.read_exact(&mut bytes).ok()?;
    let samples = bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    Some((rate.parse().ok()?, samples))
}

fn read_message<R: BufRead>(reader: &mut R) -> Option<Message> {
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let Some(rest) = line.trim_end().strip_prefix("KSTT ") else {
            continue;
        };
        if rest == "ready" {
            return Some(Message::Ready);
        }
        if let Some(text) = rest.strip_prefix("ok ") {
            return serde_json::from_str(text).ok().map(Message::Text);
        }
        if let Some(e) = rest.strip_prefix("err ") {
            return Some(Message::Error(e.to_string()));
        }
    }
}

fn write_line<W: Write>(out: &mut W, line: &str) -> io::Result<()> {
    out.write_all(format!("KSTT {}\n", line.replace(['\r', '\n'], " ")).as_bytes())?;
    out.flush()
}

pub fn worker_args(model: &ParakeetModel) -> Vec<String> {
    let path = |p: &Path| p.display().to_string();
    vec![
        path(&model.library),
        path(&model.encoder),
        path(&model.decoder),
        path(&model.joiner),
        path(&model.tokens),
        model.threads.to_string(),
    ]
}

pub fn parse_worker_args(args: &[String]) -> Result<ParakeetModel, String> {
    let [library, encoder, decoder, joiner, tokens, threads] = args else {
        return Err("argomenti worker Parakeet non validi".into());
    };
    Ok(ParakeetModel {
        library: library.into(),
        encoder: encoder.into(),
        decoder: decoder.into(),
        joiner: joiner.into(),
        tokens: tokens.into(),
        threads: threads.parse().map_err(|_| format!("thread non validi: {threads}"))?,
    })
}

pub fn run_worker(args: &[String]) -> i32 {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let recognizer = match parse_worker_args(args).and_then(|m| native::Recognizer::load(&m)) {
        Ok(r) => r,
        Err(e) => {
            let _ = write_line(&mut out, &format!("err {e}"));
            return 1;
        }
    };
    if write_line(&mut out, "ready").is_err() {
        return 1;
    }
    let stdin = io::stdin();
    let mut reader = stdin.lock();
    while let Some((rate, samples)) = read_request(&mut reader) {
        let reply = match recognizer.transcribe(&samples, rate) {
            Ok(text) => format!("ok {}", serde_json::Value::String(text)),
            Err(e) => format!("err {e}"),
        };
        if write_line(&mut out, &reply).is_err() {
            return 1;
        }
    }
    0
}

pub(crate) mod native {
    use super::ParakeetModel;
    use crate::tts::native::{cstr, sys};
    use crate::tts::version_supported;
    use std::ffi::{c_char, c_void, CStr};
    use std::path::Path;

    #[repr(C)]
    struct RecognizerConfig {
        sample_rate: i32,
        feature_dim: i32,
        encoder: *const c_char,
        decoder: *const c_char,
        joiner: *const c_char,
        paraformer: *const c_char,
        nemo_ctc: *const c_char,
        whisper_encoder: *const c_char,
        whisper_decoder: *const c_char,
        whisper_language: *const c_char,
        whisper_task: *const c_char,
        whisper_flags: [i32; 3],
        tdnn: *const c_char,
        tokens: *const c_char,
        num_threads: i32,
        debug: i32,
        provider: *const c_char,
        model_type: *const c_char,
        modeling_unit: *const c_char,
        bpe_vocab: *const c_char,
        telespeech_ctc: *const c_char,
        sense_voice: *const c_char,
        sense_voice_language: *const c_char,
        sense_voice_use_itn: i32,
        zeroed_tail: [u64; 512],
    }

    #[repr(C)]
    struct RecognizerResult {
        text: *const c_char,
        timestamps: *const f32,
        count: i32,
        tokens: *const c_char,
        tokens_arr: *const *const c_char,
        json: *const c_char,
    }

    type VersionFn = unsafe extern "C" fn() -> *const c_char;
    type CreateFn = unsafe extern "C" fn(*const RecognizerConfig) -> *const c_void;
    type HandleFn = unsafe extern "C" fn(*const c_void);
    type StreamFn = unsafe extern "C" fn(*const c_void) -> *const c_void;
    type AcceptFn = unsafe extern "C" fn(*const c_void, i32, *const f32, i32);
    type DecodeFn = unsafe extern "C" fn(*const c_void, *const c_void);
    type ResultFn = unsafe extern "C" fn(*const c_void) -> *const RecognizerResult;
    type DestroyResultFn = unsafe extern "C" fn(*const RecognizerResult);

    pub struct Recognizer {
        handle: *const c_void,
        destroy: HandleFn,
        create_stream: StreamFn,
        destroy_stream: HandleFn,
        accept: AcceptFn,
        decode: DecodeFn,
        result: ResultFn,
        destroy_result: DestroyResultFn,
    }

    impl Recognizer {
        pub fn load(model: &ParakeetModel) -> Result<Self, String> {
            let encoder = cstr(&model.encoder.display().to_string())?;
            let decoder = cstr(&model.decoder.display().to_string())?;
            let joiner = cstr(&model.joiner.display().to_string())?;
            let model_type = cstr("nemo_transducer")?;
            Self::open(&model.library, &model.tokens, model.threads, |c| {
                c.encoder = encoder.as_ptr();
                c.decoder = decoder.as_ptr();
                c.joiner = joiner.as_ptr();
                c.model_type = model_type.as_ptr();
            })
        }

        pub fn load_sense_voice(library: &Path, model: &Path, tokens: &Path, language: &str, threads: usize) -> Result<Self, String> {
            let model = cstr(&model.display().to_string())?;
            let language = cstr(language)?;
            Self::open(library, tokens, threads, |c| {
                c.sense_voice = model.as_ptr();
                c.sense_voice_language = language.as_ptr();
                c.sense_voice_use_itn = 1;
            })
        }

        fn open(library: &Path, tokens: &Path, threads: usize, fill: impl FnOnce(&mut RecognizerConfig)) -> Result<Self, String> {
            let lib = sys::open_with_deps(library)?;
            unsafe {
                let version: VersionFn = std::mem::transmute(sys::symbol(lib, "SherpaOnnxGetVersionStr")?);
                let create: CreateFn = std::mem::transmute(sys::symbol(lib, "SherpaOnnxCreateOfflineRecognizer")?);
                let destroy: HandleFn = std::mem::transmute(sys::symbol(lib, "SherpaOnnxDestroyOfflineRecognizer")?);
                let create_stream: StreamFn = std::mem::transmute(sys::symbol(lib, "SherpaOnnxCreateOfflineStream")?);
                let destroy_stream: HandleFn = std::mem::transmute(sys::symbol(lib, "SherpaOnnxDestroyOfflineStream")?);
                let accept: AcceptFn = std::mem::transmute(sys::symbol(lib, "SherpaOnnxAcceptWaveformOffline")?);
                let decode: DecodeFn = std::mem::transmute(sys::symbol(lib, "SherpaOnnxDecodeOfflineStream")?);
                let result: ResultFn = std::mem::transmute(sys::symbol(lib, "SherpaOnnxGetOfflineStreamResult")?);
                let destroy_result: DestroyResultFn =
                    std::mem::transmute(sys::symbol(lib, "SherpaOnnxDestroyOfflineRecognizerResult")?);

                let v = version();
                let v = if v.is_null() { String::new() } else { CStr::from_ptr(v).to_string_lossy().into_owned() };
                if !version_supported(&v) {
                    return Err(format!("sherpa-onnx C API {v} non supportata"));
                }

                let tokens = cstr(&tokens.display().to_string())?;
                let provider = cstr("cpu")?;

                let mut c: RecognizerConfig = std::mem::zeroed();
                c.tokens = tokens.as_ptr();
                c.num_threads = threads.max(1) as i32;
                c.provider = provider.as_ptr();
                fill(&mut c);

                let handle = create(&c);
                if handle.is_null() {
                    return Err("SherpaOnnxCreateOfflineRecognizer ha restituito NULL".into());
                }
                Ok(Self {
                    handle,
                    destroy,
                    create_stream,
                    destroy_stream,
                    accept,
                    decode,
                    result,
                    destroy_result,
                })
            }
        }

        pub fn transcribe(&self, samples: &[f32], sample_rate: u32) -> Result<String, String> {
            self.read(samples, sample_rate, |r| r.text).map(|t| t.trim().to_string())
        }

        pub fn detailed(&self, samples: &[f32], sample_rate: u32) -> Result<String, String> {
            self.read(samples, sample_rate, |r| r.json)
        }

        fn read(&self, samples: &[f32], sample_rate: u32, field: impl Fn(&RecognizerResult) -> *const c_char) -> Result<String, String> {
            unsafe {
                let stream = (self.create_stream)(self.handle);
                if stream.is_null() {
                    return Err("stream Parakeet non creato".into());
                }
                (self.accept)(stream, sample_rate as i32, samples.as_ptr(), samples.len() as i32);
                (self.decode)(self.handle, stream);
                let r = (self.result)(stream);
                let text = if r.is_null() {
                    Err("trascrizione Parakeet fallita".to_string())
                } else {
                    let p = field(&*r);
                    let text = if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() };
                    (self.destroy_result)(r);
                    Ok(text)
                };
                (self.destroy_stream)(stream);
                text
            }
        }
    }

    impl Drop for Recognizer {
        fn drop(&mut self) {
            unsafe { (self.destroy)(self.handle) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn worker_args_round_trip() {
        let m = ParakeetModel {
            library: "C:/a b/lib.dll".into(),
            encoder: "e".into(),
            decoder: "d".into(),
            joiner: "j".into(),
            tokens: "t".into(),
            threads: 4,
        };
        assert_eq!(parse_worker_args(&worker_args(&m)), Ok(m));
        assert!(parse_worker_args(&["x".into()]).is_err());
    }

    #[test]
    fn request_round_trip_and_limits() {
        let mut buf = Vec::new();
        write_request(&mut buf, &[0.0, 0.5, -1.0], 16000).unwrap();
        write_request(&mut buf, &[], 8000).unwrap();
        let mut r = Cursor::new(buf);
        assert_eq!(read_request(&mut r), Some((16000, vec![0.0, 0.5, -1.0])));
        assert_eq!(read_request(&mut r), Some((8000, vec![])));
        assert_eq!(read_request(&mut r), None);
        assert_eq!(read_request(&mut Cursor::new(b"16000 999999999\n".to_vec())), None);
    }

    #[test]
    fn replies_skip_noise_and_keep_unicode() {
        let mut buf = b"some library noise\n".to_vec();
        write_line(&mut buf, "ready").unwrap();
        let text = "Perch\u{e9} \u{e8} \"cos\u{ec}\"\nok";
        write_line(&mut buf, &format!("ok {}", serde_json::Value::String(text.into()))).unwrap();
        write_line(&mut buf, "err a\nb").unwrap();
        let mut r = Cursor::new(buf);
        assert_eq!(read_message(&mut r), Some(Message::Ready));
        assert_eq!(read_message(&mut r), Some(Message::Text(text.into())));
        assert_eq!(read_message(&mut r), Some(Message::Error("a b".into())));
        assert_eq!(read_message(&mut r), None);
    }
}
