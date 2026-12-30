use crate::dub::audio::WavReader;
use crate::tts::encode_base64;
use crate::hardware::{own_vram_mb, HardwareInfo};
use crate::worker::{allocate_port, hide_window, llama_device_args, wait_ready};
use serde_json::json;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

const READY_TIMEOUT: Duration = Duration::from_secs(120);
const CODEC_VRAM_MB: u64 = 3900;
const LINE_TIMEOUT: Duration = Duration::from_secs(600);
const FRAMES_PER_SECOND: f64 = 12.5;
const TOKENS_HEARD_PER_SECOND: f64 = 14.0;
const LONGEST_REPLY: u64 = 64 * 1024 * 1024;

pub struct Sample {
    pub wav: Vec<u8>,
    pub text: Option<String>,
}

pub struct VoiceServer {
    child: Child,
    port: u16,
    pub gpu: bool,
}

impl VoiceServer {
    pub fn start(binary: &Path, model: &Path, codec: &Path, hw: &HardwareInfo, gpu: bool) -> Result<Self, String> {
        let port = allocate_port()?;
        let mut cmd = Command::new(binary);
        cmd.arg("-m").arg(model).arg("-mm").arg(codec);
        cmd.args(["--host", "127.0.0.1", "--port", &port.to_string(), "-c", "2048", "-np", "1", "-t", &hw.cpu_cores.clamp(2, 8).to_string()]);
        if gpu && hw.accelerator == "metal" {
            cmd.args(["-ngl", "99"]);
        } else {
            cmd.args(llama_device_args(gpu, hw));
            if !codec_on_gpu(gpu, hw) {
                cmd.arg("--no-mmproj-offload");
            }
        }
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        hide_window(&mut cmd);
        let child = cmd.spawn().map_err(|e| format!("voice server: {e}"))?;
        let mut server = Self { child, port, gpu };
        wait_ready(&mut server.child, port, "/health", READY_TIMEOUT).map_err(|e| format!("voice server: {e}"))?;
        Ok(server)
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn hear(&self, wav: &[u8], seconds: f64) -> Result<String, String> {
        let body = json!({
            "messages": [{ "role": "user", "content": [{ "type": "input_audio", "input_audio": { "data": encode_base64(wav), "format": "wav" } }] }],
            "temperature": 0,
            "max_tokens": (seconds * TOKENS_HEARD_PER_SECOND) as u64 + 24,
        });
        let reply = post(&format!("http://127.0.0.1:{}/v1/chat/completions", self.port), body)?;
        let reply: serde_json::Value = serde_json::from_slice(&reply).map_err(|e| e.to_string())?;
        let text = reply["choices"][0]["message"]["content"].as_str().unwrap_or("");
        Ok(text.rsplit("<asr_text>").next().unwrap_or("").trim().to_string())
    }

    pub fn say(&self, text: &str, language: &str, voice: &Sample, seed: u32, longest: f64, scratch: &Path, stop: &dyn Fn() -> bool) -> Result<(u32, Vec<f32>), String> {
        let mut body = json!({
            "input": text,
            "lang": language,
            "speaker_ref_b64": encode_base64(&voice.wav),
            "seed": seed,
            "n_predict": (longest * FRAMES_PER_SECOND).ceil() as u64,
        });
        if let Some(said) = &voice.text {
            body["speaker_ref_text"] = json!(said);
        }
        let url = format!("http://127.0.0.1:{}/tts", self.port);
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(post(&url, body));
        });
        let wav = loop {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(reply) => break reply?,
                Err(RecvTimeoutError::Timeout) if stop() => return Err("stopped".into()),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err("voice server: request lost".into()),
            }
        };
        fs::write(scratch, wav).map_err(|e| e.to_string())?;
        let mut wav = WavReader::open(scratch)?;
        let seconds = wav.seconds();
        let samples = wav.read_mono(0.0, seconds)?;
        let _ = fs::remove_file(scratch);
        Ok((wav.rate, samples))
    }
}

fn codec_on_gpu(gpu: bool, hw: &HardwareInfo) -> bool {
    gpu && (own_vram_mb(hw) == 0 || own_vram_mb(hw) >= CODEC_VRAM_MB)
}

fn post(url: &str, body: serde_json::Value) -> Result<Vec<u8>, String> {
    let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(5)).timeout_read(LINE_TIMEOUT).build();
    let reply = agent.post(url).send_json(body).map_err(|e| match e {
        ureq::Error::Status(code, r) => format!("voice server: {code} {}", r.into_string().unwrap_or_default()),
        other => format!("voice server: {other}"),
    })?;
    let mut wav = Vec::new();
    reply.into_reader().take(LONGEST_REPLY).read_to_end(&mut wav).map_err(|e| format!("voice server: {e}"))?;
    Ok(wav)
}

impl Drop for VoiceServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
