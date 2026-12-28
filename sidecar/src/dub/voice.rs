use crate::dub::audio::WavReader;
use crate::tts::{native::Tts, read_message, write_audio, write_error, Message};
use crate::worker::hide_window;
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

pub const WORKER_ARG: &str = "voice-worker";
const READY_TIMEOUT: Duration = Duration::from_secs(180);
const LINE_TIMEOUT: Duration = Duration::from_secs(600);

pub struct VoiceWorker {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Message>,
}

impl VoiceWorker {
    pub fn spawn(library: &Path, model_dir: &Path, threads: usize, stop: &dyn Fn() -> bool) -> Result<Self, String> {
        let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
        let mut cmd = Command::new(exe);
        cmd.arg(WORKER_ARG)
            .arg(library)
            .arg(model_dir)
            .arg(threads.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        hide_window(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| format!("voice worker: {e}"))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("voice worker: no pipes".into());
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
        let worker = Self { child, stdin, rx };
        match worker.wait(READY_TIMEOUT, stop)? {
            Message::Ready(_) => Ok(worker),
            Message::Error(e) => Err(e),
            Message::Audio(..) => Err("voice worker: unexpected reply".into()),
        }
    }

    fn wait(&self, timeout: Duration, stop: &dyn Fn() -> bool) -> Result<Message, String> {
        let deadline = Instant::now() + timeout;
        loop {
            match self.rx.recv_timeout(Duration::from_millis(200)) {
                Ok(m) => return Ok(m),
                Err(RecvTimeoutError::Disconnected) => return Err("voice worker: ended".into()),
                Err(RecvTimeoutError::Timeout) if stop() => return Err("stopped".into()),
                Err(RecvTimeoutError::Timeout) if Instant::now() > deadline => return Err("voice worker: timeout".into()),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    pub fn say(&mut self, text: &str, reference: &Path, seed: u32, tail: f64, longest: f64, stop: &dyn Fn() -> bool) -> Result<(u32, Vec<f32>), String> {
        let line = json!({ "text": text, "voice": reference, "seed": seed, "tail": tail, "longest": longest }).to_string();
        writeln!(self.stdin, "{line}")
            .and_then(|_| self.stdin.flush())
            .map_err(|e| format!("voice worker: {e}"))?;
        match self.wait(LINE_TIMEOUT, stop)? {
            Message::Audio(rate, samples) => Ok((rate, samples)),
            Message::Error(e) => Err(e),
            Message::Ready(_) => Err("voice worker: unexpected reply".into()),
        }
    }
}

impl Drop for VoiceWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn answer(tts: &Tts, line: &str) -> Result<(u32, Vec<f32>), String> {
    let req: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
    let text = req["text"].as_str().unwrap_or("");
    let path = PathBuf::from(req["voice"].as_str().unwrap_or(""));
    let seed = req["seed"].as_i64().unwrap_or(1) as i32;
    let longest = req["longest"].as_f64().unwrap_or(30.0);
    let tail = req["tail"].as_f64().unwrap_or(0.24);
    let mut wav = WavReader::open(&path)?;
    let seconds = wav.seconds();
    let voice = wav.read_mono(0.0, seconds)?;
    tts.generate_like(text, &voice, wav.rate, seed, tail, longest)
}

pub fn run_worker(args: &[String]) -> i32 {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let [library, model_dir, threads] = args else { return 2 };
    let tts = match Tts::load_pocket(Path::new(library), Path::new(model_dir), threads.parse().unwrap_or(2)) {
        Ok(t) => t,
        Err(e) => {
            let _ = write_error(&mut out, &e);
            return 1;
        }
    };
    if writeln!(out, "KTTS ready {}", tts.sample_rate()).and_then(|_| out.flush()).is_err() {
        return 1;
    }
    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let sent = match answer(&tts, &line) {
            Ok((rate, samples)) => write_audio(&mut out, rate, &samples),
            Err(e) => write_error(&mut out, &e),
        };
        if sent.is_err() {
            return 1;
        }
    }
    0
}
