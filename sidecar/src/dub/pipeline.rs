mod captions;

pub use captions::prepared_until;

use super::audio::{self, Placed, RoomTone, VoiceGate, WavReader, WavWriter};
use super::export::{self, Format, Streams};
use super::listener::{self, Ear, Job, Passage};
use super::plan::{self, Line, Take};
use super::run::{self, Finished};
use super::timing::{self, Sound};
use super::voice::{Sample, VoiceServer};
use super::{awake, scripts, speakers, timbre, tools, Failure, Project, Speaker};
use crate::downloader::{self, DownloadProgress};
use crate::hardware::HardwareInfo;
use crate::manifest::ModelSpec;
use crate::server::{start_engine_update, start_profile_download, AppState};
use crate::worker::{find_file_matching, find_file_recursive, runtime_library_near, stt_threads, uses_gpu, ChatJob};
use serde_json::{json, Value};
use std::cell::Cell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const LISTENER: &str = "parakeet-tdt-0.6b-v3";
const RATE: u32 = 44_100;
const SEPARATE_SECONDS: u64 = 120;
const SEPARATE_PAD: u64 = 1;
const LISTEN_SECONDS: f64 = 24.0;
const JUDGE_BATCH: usize = 200;
const LONGEST_TAKE: f64 = 60.0;
const LANGUAGE_SAMPLES: usize = 9;
const LANGUAGE_SECONDS: f64 = 9.0;
const EAR_PAD: f64 = 0.12;
const REFERENCE_SECONDS: f64 = 10.0;
const OWN_VOICE_SECONDS: f64 = 1.0;
const QUIET_MUSIC: f64 = 0.97;
const EXTRA_TAKES: usize = 2;
const VOICE_ROUNDS: usize = 3;
const FULLER_OPTIONS: usize = 4;
const FULLER_TRIES: usize = 3;
const ON_TIME: f64 = 0.15;
const LATEST_START: f64 = 0.5;
const PIECE_FADE: f64 = 0.008;
const LEVEL_STEP: f64 = 0.02;
const OLD_VOICES: &str = "models/dub/pocket";
const CONTEXT_CHARS: usize = 6000;
const GATE_PAD: f64 = 0.1;
const NIGHT: f64 = 8.0 * 3600.0;
const SPARE_BYTES: u64 = 500_000_000;

const SOUND_ONLY: [&str; 2] = ["-f", "ba/b"];
const WHOLE_VIDEO: [&str; 6] = ["-S", "res:1080,vcodec:h264,acodec:m4a", "-f", "bv*+ba/b", "--merge-output-format", "mp4/mkv"];

type Step<T> = Result<T, Failure>;

pub struct Pipeline {
    state: Arc<AppState>,
    p: Project,
    dir: PathBuf,
    hw: HardwareInfo,
    begun: Instant,
    before: f64,
    gpu_failed: Cell<bool>,
}

impl Pipeline {
    pub fn new(state: Arc<AppState>, p: Project) -> Self {
        let dir = state.desk(p.captions).dir(&p.id);
        let hw = state.hardware_now();
        let before = p.worked;
        Self { state, p, dir, hw, begun: Instant::now(), before, gpu_failed: Cell::new(false) }
    }

    pub fn run(mut self) -> Step<()> {
        self.setup()?;
        self.fetch()?;
        self.separate()?;
        self.listen()?;
        self.translate()?;
        self.speak()?;
        self.finish()
    }

    fn desk(&self) -> &super::DubManager {
        self.state.desk(self.p.captions)
    }

    fn stopped(&self) -> bool {
        self.desk().stopped(&self.p.id)
    }

    fn check(&self) -> Step<()> {
        if self.stopped() {
            Err(Failure::new("stopped", "stopped"))
        } else {
            Ok(())
        }
    }

    fn show(&mut self, stage: &str, percent: f64) {
        self.p.stage = stage.to_string();
        self.p.percent = percent;
        self.desk().show(&self.p.id, stage, percent);
    }

    fn night(&self) -> f64 {
        let speech: f64 = self.p.lines.iter().filter(|l| l.translated).map(|l| l.seconds()).sum();
        (NIGHT - speech * timbre::PACE).max(NIGHT / 2.0)
    }

    fn worked(&self) -> f64 {
        self.before + self.begun.elapsed().as_secs_f64()
    }

    fn save(&mut self) -> Step<()> {
        self.p.worked = self.worked();
        self.desk().store(&self.p).map_err(Failure::from)
    }

    fn exec(&self, cmd: Command, on_line: impl FnMut(&str)) -> Step<Finished> {
        run::run(cmd, &|| self.stopped(), on_line).map_err(Failure::from)
    }

    fn setup(&mut self) -> Step<()> {
        self.show("setup", 0.0);
        self.profile_models()?;
        let needed = tools::needed(self.p.quality.best_separation(), self.p.is_link, &self.hw);
        if !needed.iter().any(|f| f.role == "ffmpeg") {
            return Err(Failure::new("unsupported_system", format!("{} {}", self.hw.os, self.hw.arch)));
        }
        self.install(needed, missing_listener(&self.state))?;
        let _ = fs::remove_dir_all(self.state.data_dir.join(OLD_VOICES));
        self.save()
    }

    fn install(&mut self, files: Vec<&'static tools::DubFile>, listener: Option<ModelSpec>) -> Step<()> {
        let missing: Vec<_> = files.into_iter().filter(|f| !f.installed(&self.state.data_dir)).collect();
        let total: u64 = missing.iter().map(|f| f.size_bytes).sum::<u64>() + listener.as_ref().map_or(0, |m| m.size_bytes);
        let mut before = 0;
        let data_dir = self.state.data_dir.clone();
        for file in missing {
            let dir = data_dir.clone();
            self.download(before, total, move |progress| tools::install(file, &dir, progress))?;
            before += file.size_bytes;
        }
        if let Some(model) = listener {
            let models = data_dir.join("models");
            self.download(before, total, move |progress| {
                let archive = models.join(&model.filename);
                downloader::download_file(&model.url, &archive, &model.sha256, model.verify_hf_etag, model.size_bytes, &model.display_name, progress)?;
                downloader::extract_archive(&archive, &models.join(&model.extract_dir))
            })?;
        }
        Ok(())
    }

    fn download(
        &mut self,
        before: u64,
        total: u64,
        job: impl FnOnce(&Arc<Mutex<DownloadProgress>>) -> Result<(), String> + Send + 'static,
    ) -> Step<()> {
        let progress = Arc::new(Mutex::new(DownloadProgress::default()));
        let shared = Arc::clone(&progress);
        let worker = thread::spawn(move || job(&shared));
        while !worker.is_finished() {
            let done = {
                let mut d = progress.lock().unwrap_or_else(|e| e.into_inner());
                d.cancelled = self.stopped();
                d.bytes_done
            };
            if total > 0 {
                self.show("setup", (before + done) as f64 * 100.0 / total as f64);
            }
            thread::sleep(Duration::from_millis(200));
        }
        self.check()?;
        worker
            .join()
            .unwrap_or_else(|_| Err("download thread crashed".into()))
            .map_err(|e| Failure::new("download_failed", e))
    }

    fn profile_models(&mut self) -> Step<()> {
        let mut asked = false;
        loop {
            self.check()?;
            let profile = self
                .state
                .manifest
                .profile(&self.p.profile)
                .ok_or_else(|| Failure::new("models_missing", format!("unknown profile {}", self.p.profile)))?;
            let ready = {
                let w = self.state.workers.lock().unwrap_or_else(|e| e.into_inner());
                w.profile_ready(profile, &self.state.manifest) && w.runtime_binary("llama.cpp", &self.state.manifest).is_some()
            };
            if ready {
                return self.gpu_engine();
            }
            if !self.state.downloading.load(Ordering::SeqCst) {
                if asked {
                    let error = self.state.download.lock().unwrap_or_else(|e| e.into_inner()).error.clone();
                    return Err(Failure::new("download_failed", error.unwrap_or_else(|| "the profile is not complete".into())));
                }
                start_profile_download(Arc::clone(&self.state), self.p.profile.clone());
                asked = true;
            }
            let percent = self.state.download.lock().unwrap_or_else(|e| e.into_inner()).percent;
            self.show("setup", percent);
            thread::sleep(Duration::from_millis(500));
        }
    }

    fn gpu_engine(&mut self) -> Step<()> {
        let lacks = |s: &Self| s.state.workers.lock().unwrap_or_else(|e| e.into_inner()).lacks_gpu_engine(&s.state.manifest, &s.hw);
        if lacks(self) {
            start_engine_update(Arc::clone(&self.state));
        }
        while self.state.updating_engine.load(Ordering::SeqCst) {
            self.check()?;
            thread::sleep(Duration::from_millis(500));
        }
        Ok(())
    }

    fn tool(&self, role: &str) -> Step<PathBuf> {
        tools::role_path(&self.state.data_dir, role, &self.hw)
            .ok_or_else(|| Failure::new("unsupported_system", format!("no {role} for this computer")))
    }

    fn fetch(&mut self) -> Step<()> {
        let known = self.p.media.as_ref().is_some_and(|m| m.is_file());
        if !known {
            let media = if self.p.is_link { self.fetch_link()? } else { PathBuf::from(&self.p.source) };
            self.p.media = Some(media);
            self.save()?;
        }
        let audio = self.dir.join("audio.wav");
        if self.p.separated > 0 && audio.is_file() {
            return Ok(());
        }
        self.show("extract", 10.0);
        let mut cmd = Command::new(self.tool("ffmpeg")?);
        cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(self.p.media.as_ref().expect("the media was just set"))
            .args(["-map", "0:a:0", "-vn", "-af", "aresample=async=1:min_hard_comp=0.02:first_pts=0", "-ac", "2", "-ar"])
            .arg(RATE.to_string())
            .args(["-c:a", "pcm_s16le"])
            .arg(&audio);
        let r = self.exec(cmd, |_| {})?;
        if !r.ok {
            return Err(Failure::new(media_problem(&r.errors), r.errors));
        }
        let wanted = fs::metadata(&audio).map_or(0, |m| m.len()) * 3 + SPARE_BYTES;
        if let Some(free) = awake::free_bytes(&self.dir).filter(|&f| f < wanted) {
            return Err(Failure::new("output_failed", format!("{free} bytes free, {wanted} needed")));
        }
        Ok(())
    }

    fn fetch_link(&mut self) -> Step<PathBuf> {
        self.show("download", 0.0);
        let data_dir = self.state.data_dir.clone();
        let fresh = |force: bool| {
            let progress = Arc::new(Mutex::new(DownloadProgress::default()));
            tools::ensure_ytdlp(&data_dir, force, &progress).map_err(|e| Failure::new("download_failed", e))
        };
        fresh(false)?;
        match self.ytdlp()? {
            Ok(path) => Ok(path),
            Err(first) => {
                if fresh(true)? {
                    if let Ok(path) = self.ytdlp()? {
                        return Ok(path);
                    }
                }
                Err(first)
            }
        }
    }

    fn ytdlp(&mut self) -> Step<Result<PathBuf, Failure>> {
        let mut cmd = Command::new(tools::ytdlp_path(&self.state.data_dir));
        let deno = self.tool("deno")?;
        cmd.current_dir(&self.dir)
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONUTF8", "1")
            .args(["--ignore-config", "--no-playlist", "--no-warnings", "--newline", "--no-mtime", "--no-simulate", "--progress"])
            .args(["--encoding", "utf-8", "--match-filters", "!is_live"])
            .args(if self.p.captions { &SOUND_ONLY[..] } else { &WHOLE_VIDEO[..] })
            .arg("--cache-dir")
            .arg(self.state.data_dir.join("tools").join("yt-dlp-cache"))
            .arg("--js-runtimes")
            .arg(format!("deno:{}", deno.display()))
            .arg("--ffmpeg-location")
            .arg(self.tool("ffmpeg")?)
            .args(["--print", "before_dl:KTITLE:%(title)s"])
            .args(["--print", "after_move:KFILE:%(filepath)s"])
            .args(["--progress-template", "download:KPCT:%(progress._percent_str)s"])
            .args(["-o", "source.%(ext)s", "--"])
            .arg(&self.p.source);
        let state = Arc::clone(&self.state);
        let (id, captions) = (self.p.id.clone(), self.p.captions);
        let mut title = None;
        let mut file = None;
        let mut top = 0.0f64;
        let r = self.exec(cmd, |line| {
            if let Some(t) = line.strip_prefix("KTITLE:") {
                title = Some(t.trim().to_string());
            } else if let Some(f) = line.strip_prefix("KFILE:") {
                file = Some(PathBuf::from(f.trim()));
            } else if let Some(p) = line.strip_prefix("KPCT:").and_then(|p| p.trim().trim_end_matches('%').parse::<f64>().ok()) {
                top = top.max(p);
                state.desk(captions).show(&id, "download", top / 10.0);
            }
        })?;
        if let Some(t) = title.filter(|t| !t.is_empty()) {
            self.p.title = t;
            self.save()?;
        }
        Ok(match file.map(|f| self.dir.join(f)).filter(|f| f.is_file()) {
            Some(path) if r.ok => Ok(path),
            _ => Err(link_failure(&r.errors)),
        })
    }

    fn relative(&self, path: &Path) -> String {
        match path.strip_prefix(&self.state.data_dir) {
            Ok(rel) => format!("../../{}", rel.to_string_lossy().replace('\\', "/")),
            Err(_) => path.to_string_lossy().into_owned(),
        }
    }

    fn sherpa(&self, program: &str) -> Step<Command> {
        let (binary, _) = self
            .state
            .workers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .runtime_binary("parakeet", &self.state.manifest)
            .ok_or_else(|| Failure::new("models_missing", "sherpa-onnx is not installed"))?;
        let name = if cfg!(target_os = "windows") { format!("{program}.exe") } else { program.to_string() };
        let mut cmd = Command::new(binary.with_file_name(name));
        cmd.current_dir(&self.dir).arg("--print-args=false");
        Ok(cmd)
    }

    fn threads(&self) -> usize {
        self.hw.cpu_cores.div_ceil(2).clamp(2, 8)
    }

    fn separation(&self, best: bool) -> Step<Command> {
        let mut cmd = self.sherpa("sherpa-onnx-offline-source-separation")?;
        if best {
            cmd.arg(format!("--uvr-model={}", self.relative(&self.tool("separate-best")?)));
        } else {
            let voices = self.tool("separate-fast")?;
            cmd.arg(format!("--spleeter-vocals={}", self.relative(&voices)))
                .arg(format!("--spleeter-accompaniment={}", self.relative(&voices.with_file_name("accompaniment.fp16.onnx"))));
        }
        cmd.arg(format!("--num-threads={}", self.threads()))
            .args(["--input-wav=part.wav", "--output-vocals-wav=part-vocals.wav", "--output-accompaniment-wav=part-music.wav"]);
        Ok(cmd)
    }

    fn separate(&mut self) -> Step<()> {
        let mut source = WavReader::open(&self.dir.join("audio.wav"))?;
        let (vocals_path, music_path) = (self.dir.join("vocals.wav"), self.dir.join("music.wav"));
        if !vocals_path.is_file() || !music_path.is_file() {
            self.p.separated = 0;
        }
        let mut vocals = WavWriter::resume(&vocals_path, 2, RATE, self.p.separated)?;
        let mut music = WavWriter::resume(&music_path, 2, RATE, self.p.separated)?;
        let step = SEPARATE_SECONDS * RATE as u64;
        while self.p.separated < source.frames {
            self.check()?;
            self.show("separate", 12.0 + 10.0 * self.p.separated as f64 / source.frames as f64);
            let start = self.p.separated;
            let pad = (SEPARATE_PAD * RATE as u64).min(start);
            let count = step.min(source.frames - start) as usize;
            let block = source.read(start - pad, count + pad as usize + (SEPARATE_PAD * RATE as u64) as usize)?;
            let mut part = WavWriter::resume(&self.dir.join("part.wav"), 2, RATE, 0)?;
            part.write(&block)?;
            part.finish()?;
            drop(part);
            let cmd = self.separation(self.p.quality.best_separation())?;
            let r = self.exec(cmd, |_| {})?;
            if !r.ok {
                return Err(Failure::new("separation_failed", r.errors));
            }
            for (name, out) in [("part-vocals.wav", &mut vocals), ("part-music.wav", &mut music)] {
                let mut done = WavReader::open(&self.dir.join(name))?;
                if done.rate != RATE || done.channels != 2 {
                    return Err(Failure::new("separation_failed", format!("{name}: {} Hz, {} channels", done.rate, done.channels)));
                }
                let mut samples = done.read(pad, count)?;
                samples.resize(count * 2, 0);
                out.write(&samples)?;
                out.finish()?;
            }
            self.p.separated += count as u64;
            self.save()?;
        }
        for name in ["part.wav", "part-vocals.wav", "part-music.wav"] {
            let _ = fs::remove_file(self.dir.join(name));
        }
        Ok(())
    }

    fn listen(&mut self) -> Step<()> {
        if self.p.heard {
            return Ok(());
        }
        self.show("listen", 22.0);
        let mut cmd = Command::new(self.tool("ffmpeg")?);
        cmd.current_dir(&self.dir)
            .args(["-nostdin", "-loglevel", "error", "-y", "-i", "vocals.wav", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le", "voice16.wav"]);
        let r = self.exec(cmd, |_| {})?;
        if !r.ok {
            return Err(Failure::new("internal", r.errors));
        }
        let mut voice = WavReader::open(&self.dir.join("voice16.wav"))?;
        let levels = Self::levels(&mut voice)?;
        let chunks: Vec<(f64, f64)> = audio::quiet_cuts(&levels, 0.02, LISTEN_SECONDS)
            .into_iter()
            .filter(|&(a, b)| Self::audible(&levels, a, b))
            .collect();
        self.recognize_language(&mut voice, &levels, &chunks, LANGUAGE_SAMPLES)?;
        let (wide, timed) = (scripts::wide(&self.p.spoken), scripts::timed(&self.p.spoken));
        if wide {
            self.install(tools::listeners(timed), None)?;
        }
        let sound = Sound::new(&levels, LEVEL_STEP);
        let chunks = if wide && !timed { Vec::new() } else { chunks };
        let mut words = Vec::new();
        if !chunks.is_empty() {
            let passages = chunks.iter().map(|(start, end)| ("voice16.wav".to_string(), *start, end - start)).collect();
            let results = self.transcribe(timed, passages, |part| (22.0 + 5.0 * part).min(27.0))?;
            for (result, (start, _)) in results.iter().zip(&chunks) {
                words.extend(plan::words_from_asr(result, *start));
            }
        }
        self.show("listen", 27.0);
        let mut lines = if wide && !timed { sound.turns() } else { plan::build_lines(&words, &sound) };
        if lines.is_empty() {
            return Err(Failure::new("no_speech", "no words were recognized"));
        }
        sound.settle(&mut lines);
        let mut lines = sound.gather(lines);
        let voices = self.voices(&lines.iter().map(|l| ("voice16.wav", l.start, l.end)).collect::<Vec<_>>())?;
        let seconds: Vec<f64> = lines.iter().map(Line::seconds).collect();
        let mut pitches = Vec::new();
        for l in &lines {
            pitches.push(audio::pitch(&voice.read_mono(l.start, l.seconds().min(REFERENCE_SECONDS))?, 16000));
        }
        for (line, speaker) in lines.iter_mut().zip(speakers::cast(&voices, &seconds, &pitches)) {
            line.speaker = speaker;
        }
        let mut lines = plan::merge_short(lines);
        if wide {
            lines = self.listen_again(&mut voice, lines)?;
        }
        for line in &mut lines {
            line.phrases = sound.phrases(line.start, line.end);
            if let (Some(first), Some(last)) = (line.phrases.first(), line.phrases.last()) {
                (line.start, line.end) = (first.0, last.1);
            }
        }
        let count = plan::compact_speakers(&mut lines);
        self.p.lines = lines;
        self.p.speakers = vec![Speaker { rate: plan::default_rate(&self.p.target), ..Default::default() }; count];
        self.references()?;
        self.p.heard = true;
        self.save()
    }

    fn levels(voice: &mut WavReader) -> Step<Vec<f32>> {
        let frame = 320usize;
        let mut levels = Vec::with_capacity((voice.frames / frame as u64) as usize + 1);
        let mut at = 0;
        while at < voice.frames {
            let block = voice.read(at, frame * 4096)?;
            at += block.len() as u64;
            let floats: Vec<f32> = block.iter().map(|&s| s as f32 / 32768.0).collect();
            levels.extend(floats.chunks(frame).map(audio::rms));
        }
        Ok(levels)
    }

    fn loudness(wav: &mut WavReader) -> Step<Vec<f32>> {
        let step = (wav.rate as f64 * LEVEL_STEP) as usize;
        let mut out = Vec::with_capacity(wav.frames as usize / step + 1);
        let mut at = 0;
        while at < wav.frames {
            let block = wav.read(at, step * 1024)?;
            at += (block.len() / wav.channels) as u64;
            out.extend(block.chunks(step * wav.channels).map(|c| audio::rms(&c.iter().map(|&s| s as f32 / 32768.0).collect::<Vec<_>>())));
        }
        Ok(out)
    }

    fn audible(levels: &[f32], start: f64, end: f64) -> bool {
        let frame = |at: f64| ((at / LEVEL_STEP) as usize).min(levels.len());
        levels[frame(start)..frame(end)].iter().any(|&l| l > 0.004)
    }

    fn recognize_language(&mut self, voice: &mut WavReader, levels: &[f32], chunks: &[(f64, f64)], checks: usize) -> Step<()> {
        if !self.p.spoken.is_empty() {
            return Ok(());
        }
        let loud = |start: f64| levels.iter().skip((start / LEVEL_STEP) as usize).take((LANGUAGE_SECONDS / LEVEL_STEP) as usize).sum::<f32>();
        let mut heard = Vec::new();
        let mut starts: Vec<f64> = Vec::new();
        for &(a, b) in chunks {
            let parts = ((b - a) / LANGUAGE_SECONDS).round().max(1.0) as usize;
            starts.extend((0..parts).map(|n| a + n as f64 * LANGUAGE_SECONDS));
        }
        for group in starts.chunks(starts.len().div_ceil(checks).max(1)) {
            self.check()?;
            let Some(start) = group.iter().copied().max_by(|&a, &b| loud(a).total_cmp(&loud(b))) else { continue };
            let samples = voice.read((start * 16000.0) as u64, (LANGUAGE_SECONDS * 16000.0) as usize)?;
            let mut w = WavWriter::resume(&self.dir.join("language.wav"), 1, 16000, 0)?;
            w.write(&samples)?;
            w.finish()?;
            let mut cmd = self.sherpa("sherpa-onnx-offline-language-identification")?;
            cmd.arg(format!("--whisper-encoder={}", self.relative(&self.tool("language")?)))
                .arg(format!("--whisper-decoder={}", self.relative(&self.tool("language-decoder")?)))
                .arg(format!("--num-threads={}", self.threads()))
                .arg("language.wav");
            let r = self.exec(cmd, |_| {})?;
            if !r.ok {
                return Err(Failure::new("internal", r.errors));
            }
            heard.extend(r.output.iter().rev().map(|l| l.trim().to_string()).find(|l| !l.is_empty()));
        }
        let _ = fs::remove_file(self.dir.join("language.wav"));
        eprintln!("katydid-sidecar: dub {} languages heard: {}", self.p.id, heard.join(" "));
        self.p.spoken = scripts::majority(&heard).unwrap_or_default();
        self.save()
    }

    fn listen_again(&mut self, voice: &mut WavReader, lines: Vec<Line>) -> Step<Vec<Line>> {
        self.rest_translator();
        let mut server = None;
        let mut out = Vec::new();
        let count = lines.len();
        for (n, mut line) in lines.into_iter().enumerate() {
            self.show("listen", 27.0 + 3.0 * n as f64 / count as f64);
            let from = (line.start - EAR_PAD).max(0.0);
            let seconds = line.end + EAR_PAD - from;
            let samples: Vec<f32> = voice.read_mono(from, seconds)?;
            let wav = crate::tts::encode_wav_i16(&samples, 16000);
            let mut heard = Err(String::new());
            for _ in 0..2 {
                self.check()?;
                if server.as_mut().is_none_or(|s: &mut VoiceServer| !s.alive()) {
                    server = Some(self.model_server("listen", "listen-audio")?);
                }
                let Some(ready) = server.as_ref() else { break };
                heard = ready.hear(&wav, seconds);
                if heard.is_ok() {
                    break;
                }
                self.leave_gpu(&mut server);
            }
            match heard {
                Ok(text) if scripts::believable(&text, &line.text, seconds) => line.text = text,
                Ok(_) => {}
                Err(e) if line.text.is_empty() => return Err(Failure::new("internal", e)),
                Err(e) => eprintln!("katydid-sidecar: dub line {n}: {e}"),
            }
            if line.text.chars().any(char::is_alphanumeric) {
                out.push(line);
            }
        }
        if out.is_empty() {
            return Err(Failure::new("no_speech", "no words were recognized"));
        }
        Ok(out)
    }

    fn voices(&self, spans: &[(&str, f64, f64)]) -> Step<Vec<Option<Vec<f32>>>> {
        let text = serde_json::to_string(spans).map_err(|e| Failure::from(e.to_string()))?;
        fs::write(self.dir.join("spans.json"), text).map_err(|e| Failure::from(e.to_string()))?;
        let exe = std::env::current_exe().map_err(|e| Failure::from(e.to_string()))?;
        let mut cmd = Command::new(exe);
        cmd.current_dir(&self.dir)
            .arg(speakers::WORKER_ARG)
            .arg(self.sherpa_library()?)
            .arg(self.tool("speakers")?)
            .arg(self.threads().to_string())
            .arg("spans.json");
        let r = self.exec(cmd, |_| {})?;
        let _ = fs::remove_file(self.dir.join("spans.json"));
        let voices = speakers::parse_output(&r.output);
        if !r.ok || voices.len() != spans.len() {
            return Err(Failure::new("internal", format!("{} of {} voices compared. {}", voices.len(), spans.len(), r.errors)));
        }
        Ok(voices)
    }

    fn transcribe(&self, timed: bool, passages: Vec<Passage>, percent: impl Fn(f64) -> f64) -> Step<Vec<Value>> {
        let count = passages.len();
        let job = if timed {
            let model = self.tool("listen-times")?;
            Job {
                library: self.sherpa_library()?,
                tokens: self.relative(&model.with_file_name("tokens.txt")).into(),
                threads: self.threads(),
                ear: Ear::SenseVoice { model: self.relative(&model).into(), language: self.p.spoken.clone() },
                passages,
            }
        } else {
            let model = self.state.manifest.model(LISTENER).ok_or_else(|| Failure::new("models_missing", LISTENER))?;
            let dir = self.state.data_dir.join("models").join(&model.extract_dir);
            let find = |prefix: &str| {
                let path = find_file_matching(&dir, prefix, ".onnx").ok_or_else(|| Failure::new("models_missing", prefix.to_string()))?;
                Ok::<PathBuf, Failure>(self.relative(&path).into())
            };
            let tokens = find_file_recursive(&dir, "tokens.txt").ok_or_else(|| Failure::new("models_missing", "tokens.txt"))?;
            Job {
                library: self.sherpa_library()?,
                tokens: self.relative(&tokens).into(),
                threads: stt_threads("parakeet", self.hw.cpu_cores),
                ear: Ear::Parakeet { encoder: find("encoder")?, decoder: find("decoder")?, joiner: find("joiner")? },
                passages,
            }
        };
        let text = serde_json::to_string(&job).map_err(|e| Failure::from(e.to_string()))?;
        fs::write(self.dir.join("listen.json"), text).map_err(|e| Failure::from(e.to_string()))?;
        let exe = std::env::current_exe().map_err(|e| Failure::from(e.to_string()))?;
        let mut cmd = Command::new(exe);
        cmd.current_dir(&self.dir).arg(listener::WORKER_ARG).arg("listen.json");
        let mut results = Vec::with_capacity(count);
        let r = self.exec(cmd, |line| {
            if let Some(result) = listener::parse_line(line) {
                results.push(result);
                self.desk().show(&self.p.id, &self.p.stage, percent(results.len() as f64 / count as f64));
            }
        })?;
        let _ = fs::remove_file(self.dir.join("listen.json"));
        if !r.ok || results.len() != count {
            return Err(Failure::new("internal", format!("{} of {} transcribed. {}", results.len(), count, r.errors)));
        }
        Ok(results)
    }

    fn clean(vocals: &mut WavReader, music: &mut WavReader, start: f64, seconds: f64) -> Step<f64> {
        let voice = audio::voiced_rms(&vocals.read_mono(start, seconds)?, RATE);
        let noise = audio::rms(&music.read_mono(start, seconds)?);
        Ok((voice / (voice + noise).max(1e-6)) as f64)
    }

    fn piece(&self, vocals: &mut WavReader, clean: f64, start: f64, end: f64) -> Step<Vec<f32>> {
        let from = (start - 0.04).max(0.0);
        let seconds = end + 0.08 - from;
        Ok(if clean >= QUIET_MUSIC {
            WavReader::open(&self.dir.join("audio.wav"))?.read_mono(from, seconds)?
        } else {
            vocals.read_mono(from, seconds)?
        })
    }

    fn references(&mut self) -> Step<()> {
        let mut vocals = WavReader::open(&self.dir.join("vocals.wav"))?;
        let mut music = WavReader::open(&self.dir.join("music.wav"))?;
        fs::create_dir_all(self.dir.join("voices")).map_err(|e| Failure::from(e.to_string()))?;
        for index in 0..self.p.speakers.len() {
            self.check()?;
            let mut scored: Vec<(f64, f64, usize)> = Vec::new();
            let mut spoken = 0.0;
            for (i, l) in self.p.lines.iter().enumerate().filter(|(_, l)| l.speaker == index) {
                spoken += l.seconds();
                let clean = Self::clean(&mut vocals, &mut music, l.start, l.seconds().min(REFERENCE_SECONDS))?;
                scored.push((l.seconds().min(6.0) * clean * clean, clean, i));
            }
            scored.sort_by(|a, b| b.0.total_cmp(&a.0));
            let mut sample: Vec<f32> = Vec::new();
            for (n, (_, clean, i)) in scored.into_iter().enumerate() {
                let line = &self.p.lines[i];
                let have = sample.len() as f64 / RATE as f64;
                if have >= 5.0 || (n > 0 && have + line.seconds() > REFERENCE_SECONDS + 0.5) {
                    break;
                }
                sample.extend(self.piece(&mut vocals, clean, line.start, line.end)?);
                sample.extend(std::iter::repeat_n(0.0, RATE as usize / 5));
            }
            level_out(&mut sample);
            let name = format!("voices/{index}.wav");
            fs::write(self.dir.join(&name), crate::tts::encode_wav_i16(&sample, RATE)).map_err(|e| Failure::from(e.to_string()))?;
            let speaker = &mut self.p.speakers[index];
            speaker.seconds = spoken;
            speaker.pitch = audio::pitch(&sample, RATE);
            speaker.reference = Some(name);
        }
        let known = self.p.speakers.clone();
        for speaker in self.p.speakers.iter_mut().filter(|s| s.seconds < OWN_VOICE_SECONDS) {
            if let Some(donor) = closest_voice(speaker, &known) {
                speaker.reference = donor.reference.clone();
            }
        }
        Ok(())
    }

    fn sample(&self, speaker: usize) -> Step<Sample> {
        let speaker = &self.p.speakers[speaker];
        let native = speaker.native.as_deref().zip(plan::voice_text(&self.p.target));
        let (name, text) = match native {
            Some((name, text)) => (name, Some(text.to_string())),
            None => (speaker.reference.as_deref().unwrap_or("voices/0.wav"), None),
        };
        let wav = fs::read(self.dir.join(name)).map_err(|e| Failure::from(e.to_string()))?;
        Ok(Sample { wav, text })
    }

    fn native_voices(&mut self) -> Step<()> {
        let Some(text) = plan::voice_text(&self.p.target) else { return Ok(()) };
        let mut server = None;
        for speaker in 0..self.p.speakers.len() {
            let speaks = self.p.lines.iter().any(|l| l.speaker == speaker && l.translated);
            if !speaks || self.p.speakers[speaker].native.is_some() {
                continue;
            }
            let reference = self.p.speakers[speaker].reference.clone();
            let shared = self.p.speakers.iter().find(|s| s.native.is_some() && s.reference == reference);
            let native = match shared.and_then(|s| s.native.clone()) {
                Some(name) => Some(name),
                None => self.native_voice(&mut server, speaker, text)?,
            };
            self.p.speakers[speaker].native = native;
            self.save()?;
        }
        Ok(())
    }

    fn native_voice(&mut self, server: &mut Option<VoiceServer>, speaker: usize, text: &str) -> Step<Option<String>> {
        let voice = self.sample(speaker)?;
        let (shortest, longest) = (plan::shortest_seconds(text), plan::estimate_seconds(text, self.p.speakers[speaker].rate) * 2.2 + 1.0);
        self.rest_translator();
        let tries = self.p.quality.voices();
        let mut takes: Vec<Take> = Vec::new();
        for n in 0..tries * VOICE_ROUNDS {
            self.check()?;
            if n > 0 && n % tries == 0 {
                self.judge_voices(speaker, &mut takes)?;
                if takes.iter().any(|t| t.clear() && t.tone <= plan::SAME_TONE) {
                    break;
                }
            }
            if server.as_mut().is_none_or(|s| !s.alive()) {
                *server = Some(self.model_server("voice", "voice-codec")?);
            }
            let Some(ready) = server.as_ref() else { break };
            match ready.say(text, &self.p.target, &voice, n as u32 + 1, longest + 0.5, &self.dir.join("said.wav"), &|| self.stopped()) {
                Ok((rate, samples)) => {
                    let speech = audio::trim_silence(&samples, rate);
                    let seconds = speech.len() as f64 / rate as f64;
                    if seconds >= shortest && seconds <= longest {
                        let audio = format!("voices/{speaker}-native{n}.wav");
                        fs::write(self.dir.join(&audio), crate::tts::encode_wav_i16(speech, rate)).map_err(|e| Failure::from(e.to_string()))?;
                        let tone = plan::tone_apart(audio::pitch(speech, rate), self.p.speakers[speaker].pitch);
                        takes.push(Take { audio, text: text.to_string(), seconds, tone, ..Default::default() });
                    }
                }
                Err(_) if self.stopped() => return self.check().map(|_| None),
                Err(e) => {
                    eprintln!("katydid-sidecar: dub voice {speaker}: {e}");
                    self.leave_gpu(server);
                }
            }
        }
        self.judge_voices(speaker, &mut takes)?;
        let best = takes.into_iter().filter(Take::clear).max_by(|a, b| a.score().total_cmp(&b.score()));
        Ok(best.map(|t| t.audio))
    }

    fn judge_voices(&self, speaker: usize, takes: &mut [Take]) -> Step<()> {
        let fresh: Vec<&mut Take> = takes.iter_mut().filter(|t| t.clarity.is_none()).collect();
        if fresh.is_empty() {
            return Ok(());
        }
        let heard = self.transcribe(false, fresh.iter().map(|t| (t.audio.clone(), 0.0, LONGEST_TAKE)).collect(), |_| self.p.percent)?;
        let original = self.p.speakers[speaker].reference.clone().unwrap_or_else(|| format!("voices/{speaker}.wav"));
        let spans: Vec<(&str, f64, f64)> = std::iter::once(&original).chain(fresh.iter().map(|t| &t.audio)).map(|n| (n.as_str(), 0.0, 12.0)).collect();
        let voices = self.voices(&spans)?;
        for (n, take) in fresh.into_iter().enumerate() {
            take.clarity = Some(plan::similarity(&take.text, heard[n]["text"].as_str().unwrap_or("")));
            take.likeness = voices[0].as_ref().zip(voices[n + 1].as_ref()).map(|(a, b)| speakers::dot(a, b) as f64);
        }
        Ok(())
    }

    fn ask(&self, system: &str, user: &str, max_tokens: usize, temperature: f64) -> Step<String> {
        let body = json!({
            "messages": [{ "role": "system", "content": system }, { "role": "user", "content": user }],
            "max_tokens": max_tokens,
            "temperature": temperature,
        });
        let mut problem = String::new();
        for attempt in 0..3 {
            self.check()?;
            let job = {
                let mut w = self.state.workers.lock().unwrap_or_else(|e| e.into_inner());
                if attempt > 0 || w.llm.is_none() {
                    w.load_profile(&self.p.profile, &self.state.manifest, &self.hw)
                        .map_err(|e| Failure::new("models_missing", e))?;
                }
                w.prepare_chat(body.clone(), &self.state.manifest)
            };
            self.state.chats.fetch_add(1, Ordering::SeqCst);
            let reply = job.and_then(ChatJob::run);
            self.state.chats.fetch_sub(1, Ordering::SeqCst);
            match reply {
                Ok(v) => {
                    let text = v["choices"][0]["message"]["content"].as_str().unwrap_or("");
                    let text = text.rsplit("</think>").next().unwrap_or("").trim().to_string();
                    return Ok(text);
                }
                Err((_, e)) => problem = e,
            }
        }
        Err(Failure::new("translation_failed", problem))
    }

    fn study(&mut self) -> Step<()> {
        if !self.p.language.is_empty() {
            return Ok(());
        }
        let spoken: Vec<&str> = self.p.lines.iter().map(|l| l.text.as_str()).collect();
        let sure = scripts::wide(&self.p.spoken).then(|| self.p.spoken.clone());
        let heard = sure.or_else(|| plan::detect_language(&spoken.join(" ")).map(str::to_string));
        if heard.as_deref() == Some(self.p.target.as_str()) {
            return Err(Failure::new("same_language", self.p.target.clone()));
        }
        let mut transcript = String::new();
        let every = (self.p.lines.iter().map(|l| l.text.len() + 12).sum::<usize>() / CONTEXT_CHARS).max(1);
        for l in self.p.lines.iter().enumerate().filter(|(i, _)| (i / 12) % every == 0).map(|(_, l)| l) {
            transcript.push_str(&format!("Speaker {}: {}\n", l.speaker + 1, l.text));
        }
        let target = plan::language_name(&self.p.target);
        let system = format!(
            "You prepare the dubbing of a video into {target}. Read the transcript (it may contain recognition errors) and reply ONLY with JSON: \
             {{\"language\": \"two-letter code of the language of the transcript\", \"notes\": \"in English, at most 90 words: what the video is, who the speakers are, \
             how each one talks, whether they would address each other formally or informally in {target}, names and technical terms to keep\"}}"
        );
        let reply = self.ask(&system, &transcript, 400, 0.2)?;
        let (language, notes) = parse_study(&reply);
        self.p.language = match heard {
            Some(code) => code,
            None if !self.p.spoken.is_empty() && self.p.spoken != self.p.target => self.p.spoken.clone(),
            None if language == self.p.target => "und".to_string(),
            None => language,
        };
        self.p.context = notes;
        self.save()
    }

    fn translate(&mut self) -> Step<()> {
        self.show("translate", 30.0);
        self.study()?;
        let wav = WavReader::open(&self.dir.join("audio.wav"))?.seconds();
        let count = self.p.lines.len();
        for i in 0..count {
            self.check()?;
            self.show("translate", 30.0 + 25.0 * i as f64 / count as f64);
            if !self.p.lines[i].options.is_empty() {
                continue;
            }
            let options = if scripts::wordless(&self.p.lines[i].text) {
                Vec::new()
            } else if let Some(before) = plan::said_before(&self.p.lines, i) {
                before.options.clone()
            } else {
                match self.versions(i, None)? {
                    none if none.is_empty() => self.versions(i, None)?,
                    some => some,
                }
            };
            let line = &self.p.lines[i];
            let rate = self.p.speakers[line.speaker].rate;
            let choice = plan::choose(&options, &line.text, line.seconds(), plan::room_after(&self.p.lines, i, wav), rate);
            let line = &mut self.p.lines[i];
            line.translated = choice.is_some();
            line.translation = choice.map(|c| options[c].clone()).unwrap_or_default();
            line.options = if options.is_empty() { vec![String::new()] } else { options };
            let (text, rate) = (self.p.lines[i].translation.clone(), self.p.speakers[self.p.lines[i].speaker].rate);
            self.lengthen(i, &text, rate)?;
            self.save()?;
        }
        if !self.p.lines.iter().any(|l| l.translated) {
            return Err(Failure::new("translation_failed", "no line could be translated"));
        }
        Ok(())
    }

    fn lengthen(&mut self, index: usize, short: &str, rate: f64) -> Step<bool> {
        for _ in 0..FULLER_TRIES {
            if let Some(full) = self.fuller(index, short, rate)? {
                let line = &mut self.p.lines[index];
                line.options.push(full.clone());
                line.translation = full;
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn fuller(&self, index: usize, short: &str, rate: f64) -> Step<Option<String>> {
        let line = &self.p.lines[index];
        let said = &line.text;
        let Some(words) = plan::wanted_words(line, short, rate).filter(|_| line.translated) else { return Ok(None) };
        let (from, to) = (plan::language_name(&self.p.language), plan::language_name(&self.p.target));
        if from == plan::language_name("") {
            return Ok(None);
        }
        let system = format!(
            "You adapt dubbing scripts in {to}. The voice actor finishes too early, so you say the same line in more words. Ways to do it: full forms instead of \
             short ones, a longer everyday expression for the same thing, a verb phrase instead of one word, words that only connect. Use simple \
             everyday words, like friends talking, never formal or written ones, and do not say the same thing twice. It must sound natural when spoken, by the same person, in the same tone. Never add a fact, a reason, a name, a feeling, a question or a second sentence that the original does \
             not say. Reply ONLY with the numbered {to} lines."
        );
        let now = short.split_whitespace().count();
        let listener = plan::listener(&self.p.lines, index).and_then(|one| self.p.speakers[one].pitch);
        let user = format!(
            "Original {from} line: {said}\n{to} line now, {now} words: {short}\n\nWrite {FULLER_OPTIONS} different {to} versions of about {words} words each.{}",
            plan::who_talks(line.speaker + 1, self.p.speakers[line.speaker].pitch, listener, to)
        );
        let reply = self.ask(&system, &user, 120 + FULLER_OPTIONS * 120, 0.6)?;
        let mut options = plan::parse_options(&reply, said, FULLER_OPTIONS);
        options.retain(|o| plan::could_be(o, &self.p.target, &self.p.language));
        let options = plan::fuller(options, line, short, rate);
        if options.is_empty() {
            return Ok(None);
        }
        let system = format!("Translate each numbered line from {to} to {from}, literally and completely. Reply ONLY with the numbered {from} lines.");
        let list: Vec<String> = std::iter::once(short).chain(options.iter().map(String::as_str)).enumerate().map(|(n, o)| format!("{}. {o}", n + 1)).collect();
        let back = plan::numbered_lines(&self.ask(&system, &list.join("\n"), 120 + list.len() * 120, 0.0)?);
        if back.len() != list.len() {
            return Ok(None);
        }
        let same = "Compare sentence A with sentence B. Does B say something that A does not say, or miss or change something that A says? Different words with \
                    the same meaning are fine. Look at who, what, where, when, how and how sure. Reply SAME or DIFFERENT, one word.";
        let spoken = format!("Is this a sentence that a native {to} speaker could really say aloud, with correct grammar? Reply YES or NO, one word.");
        for (option, meaning) in options.into_iter().zip(&back[1..]) {
            if plan::same_ideas(said, &back[0], meaning)
                && self.ask(same, &format!("A: {said}\nB: {meaning}"), 4, 0.0)?.to_uppercase().starts_with("SAME")
                && self.ask(&spoken, &option, 4, 0.0)?.to_uppercase().starts_with("YES")
            {
                return Ok(Some(option));
            }
        }
        Ok(None)
    }

    fn versions(&self, index: usize, misfit: Option<(&str, f64)>) -> Step<Vec<String>> {
        let line = &self.p.lines[index];
        let target = plan::language_name(&self.p.target);
        let wanted = self.p.quality.options();
        let rate = self.p.speakers[line.speaker].rate;
        let chars = |seconds: f64| ((seconds * rate * plan::chars_per_syllable(&self.p.target)) as usize).max(4);
        let manners = if scripts::wide(&self.p.language) {
            format!(
                "The original is not a European language: never invent a name; words like senpai, oppa, ajusshi, onii-chan or shifu are ways to address \
                 someone, so say what a native {target} speaker would say or leave them out; replace set phrases such as greetings and table manners with \
                 the usual {target} ones; work out from the context who is speaking and to whom. "
            )
        } else {
            String::new()
        };
        let system = format!(
            "You write dubbing scripts in {target}. A voice actor will speak your text over the original video, in the same time as the original line. \
             Translate the meaning, not word by word, the way a native speaker would really say it. Keep names, register and emotion. Say only what the original says: never add \
             greetings, questions, comments or other words to fill the time; a shorter text is fine. {manners}\
             Write numbers and symbols as spoken words. Reply ONLY with the {target} text: no notes, no quotes, no speaker names, no stage directions."
        );
        let mut user = String::new();
        if !self.p.context.is_empty() {
            user.push_str(&format!("About the video: {}\n\n", self.p.context));
        }
        let before = &self.p.lines[index.saturating_sub(4)..index];
        if !before.is_empty() {
            user.push_str("Lines before:\n");
            for l in before {
                user.push_str(&format!("Speaker {}: {} => {}\n", l.speaker + 1, l.text, l.translation));
            }
            user.push('\n');
        }
        if let Some(next) = self.p.lines.get(index + 1) {
            user.push_str(&format!("Line after, only for context: {}\n\n", next.text));
        }
        user.push_str(&format!("Line to translate, said by speaker {} in {:.1} seconds:\n{}\n\n", line.speaker + 1, line.seconds(), line.text));
        let fits = plan::natural_chars(&line.text, &self.p.target).map_or(usize::MAX, |n| n.max(12)).min(chars(line.seconds()));
        match misfit {
            None if wanted == 1 => user.push_str(&format!("Write one {target} translation of about {fits} characters.")),
            None => user.push_str(&format!(
                "Write {wanted} different {target} translations, one per line, numbered. The first is the most natural; the others say the same with a \
                 different length, all close to {fits} characters."
            )),
            Some((text, seconds)) => {
                user.push_str(&format!(
                    "This {target} version is too long: \"{text}\". It takes {seconds:.1} seconds instead of {:.1}. Write {} shorter {target} versions, \
                     one per line, numbered, with the same meaning, nothing added, and at most {} characters each.",
                    line.seconds(),
                    wanted.max(2),
                    ((text.chars().count() as f64) * line.seconds() / seconds) as usize
                ));
            }
        }
        let listener = plan::listener(&self.p.lines, index).and_then(|one| self.p.speakers[one].pitch);
        user.push_str(&plan::who_talks(line.speaker + 1, self.p.speakers[line.speaker].pitch, listener, target));
        user.push_str(&format!(" Write in {target} only."));
        let reply = self.ask(&system, &user, 60 + wanted.max(2) * 220, if wanted == 1 { 0.2 } else { 0.5 })?;
        let mut options = plan::parse_options(&reply, &line.text, wanted.max(2));
        options.retain(|o| plan::could_be(o, &self.p.target, &self.p.language));
        if misfit.is_some() || options.iter().any(|o| !plan::padded(o, &line.text)) {
            options.retain(|o| !plan::padded(o, &line.text));
        }
        Ok(options)
    }

    fn speak(&mut self) -> Step<()> {
        self.show("voice", 55.0);
        fs::create_dir_all(self.dir.join("lines")).map_err(|e| Failure::from(e.to_string()))?;
        let total = WavReader::open(&self.dir.join("audio.wav"))?.seconds();
        self.native_voices()?;
        let takes = self.p.quality.takes();
        let rounds = takes + EXTRA_TAKES;
        for take in 0..rounds {
            let chances = plan::Chances::new(&self.p.lines);
            let mut todo: Vec<usize> = (0..self.p.lines.len())
                .filter(|&i| {
                    let l = &self.p.lines[i];
                    let worth = take == 0 || !self.good(i, total, false) || (!self.good(i, total, take < takes) && chances.gain(l) >= self.p.quality.worthwhile());
                    l.translated && l.tried <= take && worth
                })
                .collect();
            if take > 0 {
                let score = |i: usize| self.p.lines[i].best().map_or(f64::NEG_INFINITY, Take::score);
                todo.sort_by(|&a, &b| score(a).total_cmp(&score(b)));
                if self.worked() > self.night() {
                    todo.retain(|&i| take <= EXTRA_TAKES && !self.p.lines[i].best().is_some_and(Take::clear));
                }
            }
            if take > 0 && take <= self.p.quality.rewrites() {
                self.rewrite(&todo, total)?;
                self.fill(&mut todo, take)?;
            }
            if todo.is_empty() {
                continue;
            }
            self.rest_translator();
            let mut server = None;
            for (n, &i) in todo.iter().enumerate() {
                self.check()?;
                if take > 0 && self.worked() > self.night() && self.p.lines[i].best().is_some_and(Take::clear) {
                    continue;
                }
                let stage = if take < takes { "voice" } else { "check" };
                self.show(stage, 55.0 + 38.0 * (take as f64 + n as f64 / todo.len() as f64) / rounds as f64);
                self.perform(&mut server, i, take, total)?;
                self.save()?;
            }
            drop(server);
            self.judge()?;
        }
        self.bring_closer()?;
        for (i, line) in self.p.lines.iter_mut().enumerate().filter(|(_, l)| l.translated) {
            match line.best().map(|t| t.text.clone()) {
                Some(text) => line.translation = text,
                None => {
                    eprintln!("katydid-sidecar: dub line {i} keeps the original voice");
                    line.translated = false;
                }
            }
        }
        self.save()
    }

    fn good(&self, index: usize, total: f64, demanding: bool) -> bool {
        let line = &self.p.lines[index];
        let alike = |t: &Take| t.likeness.is_none_or(|l| l >= self.p.quality.likeness()) && t.drift <= ON_TIME && t.tone <= plan::NEAR_TONE;
        line.best().is_some_and(|t| t.clear() && (!demanding || alike(t)) && plan::acceptable(line, t.seconds, plan::room_after(&self.p.lines, index, total)))
    }

    fn rest_translator(&self) {
        if self.state.chats.load(Ordering::SeqCst) == 0 {
            self.state.workers.lock().unwrap_or_else(|e| e.into_inner()).unload();
        }
    }

    fn rewrite(&mut self, todo: &[usize], total: f64) -> Step<()> {
        let until = (self.worked() + self.night()) / 2.0;
        for &i in todo {
            self.check()?;
            if self.worked() > until {
                break;
            }
            let line = &self.p.lines[i];
            let room = plan::room_after(&self.p.lines, i, total);
            let Some(best) = line.best().filter(|t| !plan::acceptable(line, t.seconds, room)) else { continue };
            let mut fresh = if best.seconds > line.seconds() { self.versions(i, Some((&best.text, best.seconds)))? } else { Vec::new() };
            fresh.extend(line.options.iter().cloned());
            fresh.retain(|o| !o.is_empty() && !line.takes.iter().any(|t| t.text == *o));
            let rate = self.p.speakers[line.speaker].rate;
            if let Some(choice) = plan::choose(&fresh, &line.text, line.seconds(), room, rate) {
                self.p.lines[i].translation = fresh.swap_remove(choice);
                self.save()?;
            }
        }
        Ok(())
    }

    fn fill(&mut self, todo: &mut Vec<usize>, take: usize) -> Step<()> {
        let until = (self.worked() + self.night()) / 2.0;
        for i in 0..self.p.lines.len() {
            self.check()?;
            if self.worked() > until {
                break;
            }
            let line = &self.p.lines[i];
            let Some(best) = line.best().filter(|t| line.translated && line.tried <= take && t.clear()) else { continue };
            let (text, rate) = (best.text.clone(), plan::measured_rate(&best.text, best.seconds));
            if self.lengthen(i, &text, rate)? {
                self.save()?;
                if !todo.contains(&i) {
                    todo.push(i);
                }
            }
        }
        Ok(())
    }

    fn sherpa_library(&self) -> Step<PathBuf> {
        let binary = self.sherpa("sherpa-onnx-offline")?;
        runtime_library_near(Path::new(binary.get_program()), crate::tts::C_API_LIBRARY)
            .ok_or_else(|| Failure::new("models_missing", crate::tts::C_API_LIBRARY))
    }

    fn model_server(&self, model: &str, codec: &str) -> Step<VoiceServer> {
        let (binary, _) = self
            .state
            .workers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .runtime_binary("llama.cpp", &self.state.manifest)
            .ok_or_else(|| Failure::new("models_missing", "llama.cpp is not installed"))?;
        let (model, codec) = (self.tool(model)?, self.tool(codec)?);
        let start = |gpu| VoiceServer::start(&binary, &model, &codec, &self.hw, gpu);
        let gpu = uses_gpu(&binary, &self.hw) && !self.gpu_failed.get();
        let server = if gpu {
            start(true).or_else(|e| {
                eprintln!("katydid-sidecar: {e} on the GPU, using the CPU");
                start(false)
            })
        } else {
            start(false)
        };
        server.map_err(|e| Failure::new("voice_failed", e))
    }

    fn leave_gpu(&self, server: &mut Option<VoiceServer>) {
        if server.as_ref().is_some_and(|s| s.gpu) {
            self.gpu_failed.set(true);
            *server = None;
        }
    }

    fn perform(&mut self, server: &mut Option<VoiceServer>, index: usize, take: usize, total: f64) -> Step<()> {
        let line = &self.p.lines[index];
        let (slot, speaker) = (line.seconds(), line.speaker);
        let room = plan::room_after(&self.p.lines, index, total);
        let mut text = line.translation.clone();
        let expected = plan::estimate_seconds(&text, self.p.speakers[speaker].rate);
        let (shortest, longest) = (plan::shortest_seconds(&text), expected * 2.2 + 1.0);
        if !text.ends_with(['.', '!', '?', '…']) {
            text.push('.');
        }
        let voice = self.sample(speaker)?;
        for retry in 0..2 {
            self.check()?;
            if server.as_mut().is_none_or(|s| !s.alive()) {
                *server = Some(self.model_server("voice", "voice-codec")?);
            }
            let Some(ready) = server.as_ref() else { break };
            let seed = (take * 10 + retry + 1) as u32;
            let said = ready.say(&text, &self.p.target, &voice, seed, longest + 0.5, &self.dir.join("said.wav"), &|| self.stopped());
            let (rate, samples) = match said {
                Ok(s) => s,
                Err(_) if self.stopped() => return self.check(),
                Err(e) => {
                    eprintln!("katydid-sidecar: dub line {index}: {e}");
                    self.leave_gpu(server);
                    continue;
                }
            };
            let speech = audio::trim_silence(&samples, rate);
            let seconds = speech.len() as f64 / rate as f64;
            if seconds < shortest || seconds > longest {
                continue;
            }
            let name = format!("lines/{index:05}-{take}.wav");
            fs::write(self.dir.join(&name), crate::tts::encode_wav_i16(speech, rate)).map_err(|e| Failure::from(e.to_string()))?;
            let original = self.p.lines[index].spans();
            let pieces = timing::align(&original, &Sound::of(speech, rate).spoken(0.0, seconds, &[]), room);
            let drift = if pieces.is_empty() { plan::misfit(seconds, slot, room) } else { timing::drift(&pieces, &original) };
            let pace = &mut self.p.speakers[speaker].rate;
            *pace = plan::updated_rate(*pace, &text, seconds);
            let text = self.p.lines[index].translation.clone();
            let missing = self.p.lines[index].missing(seconds);
            self.p.lines[index].takes.push(Take { audio: name, text, seconds, drift, clarity: None, likeness: None, words: Vec::new(), missing, tone: 0.0 });
            break;
        }
        self.p.lines[index].tried = take + 1;
        Ok(())
    }

    fn bring_closer(&mut self) -> Step<()> {
        let closer = |i: usize| format!("lines/{i:05}-closer.wav");
        let mut made = self.already_closer(closer);
        let mut jobs = Vec::new();
        for (index, speaker) in self.p.speakers.iter().enumerate() {
            let lines: Vec<(String, String)> = self
                .p
                .lines
                .iter()
                .enumerate()
                .filter(|(i, l)| l.speaker == index && !made.contains(&closer(*i)) && !l.takes.iter().any(|t| t.audio == closer(*i)))
                .filter_map(|(i, l)| Some((l.best().filter(|t| t.clear() && t.seconds >= plan::CONVERTIBLE)?.audio.clone(), closer(i))))
                .collect();
            let Some(reference) = speaker.reference.as_ref().filter(|_| !lines.is_empty()) else { continue };
            let voice = format!("voices/{index}-guide.wav");
            let mut cmd = Command::new(self.tool("ffmpeg")?);
            cmd.current_dir(&self.dir).args(["-nostdin", "-loglevel", "error", "-y", "-i", reference, "-ac", "1", "-ar"]);
            cmd.arg(timbre::RATE.to_string()).args(["-c:a", "pcm_s16le", &voice]);
            if self.exec(cmd, |_| {})?.ok {
                jobs.push(timbre::Job { voice, lines });
            }
        }
        let count: usize = jobs.iter().map(|j| j.lines.len()).sum();
        if count > 0 {
            self.rest_translator();
            self.show("check", 90.0);
            let text = serde_json::to_string(&jobs).map_err(|e| Failure::from(e.to_string()))?;
            fs::write(self.dir.join("closer.json"), text).map_err(|e| Failure::from(e.to_string()))?;
            let library = self.sherpa_library()?.with_file_name(crate::tts::native::onnxruntime_name());
            let mut cmd = Command::new(std::env::current_exe().map_err(|e| Failure::from(e.to_string()))?);
            cmd.current_dir(&self.dir).arg(timbre::WORKER_ARG).arg(library).arg(self.tool("timbre-encoder")?).arg(self.tool("timbre-decoder")?);
            cmd.arg(self.hw.cpu_cores.clamp(2, 8).to_string()).arg("closer.json");
            let before = made.len();
            let r = self.exec(cmd, |line| {
                if let Some(name) = timbre::finished(line) {
                    made.push(name.to_string());
                    self.desk().show(&self.p.id, &self.p.stage, 90.0 + 3.0 * (made.len() - before) as f64 / count as f64);
                }
            })?;
            let _ = fs::remove_file(self.dir.join("closer.json"));
            self.check()?;
            if !r.ok || made.len() - before < count {
                eprintln!("katydid-sidecar: {} of {count} lines brought closer to the original voice. {}", made.len() - before, r.errors);
            }
        }
        let mut raw = Vec::new();
        for (i, line) in self.p.lines.iter_mut().enumerate() {
            let audio = closer(i);
            if let Some(best) = line.best().filter(|_| made.contains(&audio)).cloned() {
                raw.push((i, best.clone()));
                line.takes.push(Take { audio, clarity: None, likeness: None, words: Vec::new(), ..best });
            }
        }
        self.judge()?;
        for (i, raw) in raw {
            self.p.lines[i].takes.retain(|t| t.audio != closer(i) || t.improves(&raw));
        }
        self.save()
    }

    fn already_closer(&self, closer: impl Fn(usize) -> String) -> Vec<String> {
        let saved = |name: &str| fs::metadata(self.dir.join(name)).and_then(|m| m.modified()).ok();
        let fresh = |i: usize, l: &plan::Line| {
            let name = closer(i);
            let after = saved(&name)? > saved(&l.best()?.audio)?;
            (after && !l.takes.iter().any(|t| t.audio == name)).then_some(name)
        };
        self.p.lines.iter().enumerate().filter_map(|(i, l)| fresh(i, l)).collect()
    }

    fn judge(&mut self) -> Step<()> {
        let fresh: Vec<(usize, usize)> = self
            .p
            .lines
            .iter()
            .enumerate()
            .flat_map(|(i, l)| l.takes.iter().enumerate().filter(|(_, t)| t.clarity.is_none()).map(move |(k, _)| (i, k)))
            .collect();
        for batch in fresh.chunks(JUDGE_BATCH) {
            self.check()?;
            let names: Vec<String> = batch.iter().map(|&(i, k)| self.p.lines[i].takes[k].audio.clone()).collect();
            let passages = names.iter().map(|n| (n.clone(), 0.0, LONGEST_TAKE)).collect();
            let heard = self.transcribe(false, passages, |_| self.p.percent)?;
            let originals: Vec<String> = (0..self.p.speakers.len()).map(|s| format!("voices/{s}.wav")).collect();
            let spans: Vec<(&str, f64, f64)> = originals.iter().chain(&names).map(|n| (n.as_str(), 0.0, 12.0)).collect();
            let voices = self.voices(&spans)?;
            let total = WavReader::open(&self.dir.join("audio.wav"))?.seconds();
            for (n, &(i, k)) in batch.iter().enumerate() {
                let words: Vec<f64> = plan::words_from_asr(&heard[n], 0.0).iter().map(|w| w.start).collect();
                let mut wav = WavReader::open(&self.dir.join(&names[n]))?;
                let seconds = wav.seconds();
                let sound = wav.read_mono(0.0, seconds)?;
                let tone = plan::tone_apart(audio::pitch(&sound, wav.rate), self.p.speakers[self.p.lines[i].speaker].pitch);
                let spoken = Sound::of(&sound, wav.rate).spoken(0.0, seconds, &words);
                let original = self.p.lines[i].spans();
                let pieces = timing::align(&original, &spoken, plan::room_after(&self.p.lines, i, total));
                let line = &mut self.p.lines[i];
                if !pieces.is_empty() {
                    line.takes[k].drift = timing::drift(&pieces, &original);
                }
                line.takes[k].words = words;
                let likeness = match (&voices[line.speaker], &voices[originals.len() + n]) {
                    (Some(a), Some(b)) => Some(speakers::dot(a, b) as f64),
                    _ => None,
                };
                let take = &mut line.takes[k];
                take.clarity = Some(plan::similarity(&take.text, heard[n]["text"].as_str().unwrap_or("")));
                take.likeness = likeness;
                take.tone = tone;
            }
            self.save()?;
        }
        Ok(())
    }

    fn placed(&self, index: usize, vocals: &mut WavReader, total: f64) -> Step<Vec<Placed>> {
        let line = &self.p.lines[index];
        let Some(take) = line.best() else { return Ok(Vec::new()) };
        let mut wav = WavReader::open(&self.dir.join(&take.audio))?;
        let seconds = wav.seconds();
        let speech = wav.read_mono(0.0, seconds)?;
        let original = line.spans();
        let sound = Sound::of(&speech, wav.rate);
        let mut heard = sound.spoken(0.0, seconds, &take.words);
        if heard.is_empty() {
            heard.push((0.0, seconds));
        }
        let level = audio::voiced_rms(&speech, wav.rate);
        let loud = audio::voiced_rms(&vocals.read_mono(line.start, line.seconds())?, RATE);
        let gain = if loud > 0.002 && level > 0.0 { (loud / level).clamp(0.2, 4.0) } else { 1.0 };
        let pieces = timing::align(&original, &heard, plan::room_after(&self.p.lines, index, total));
        let mut out = Vec::new();
        for (n, p) in pieces.iter().enumerate() {
            let lead = if n == 0 { p.from.min(0.04) } else { ((p.from - pieces[n - 1].to) / 2.0).min(0.04) };
            let tail = pieces.get(n + 1).map_or(seconds - p.to, |next| (next.from - p.to) / 2.0).min(0.12);
            let mut cmd = Command::new(self.tool("ffmpeg")?);
            cmd.current_dir(&self.dir).args(["-nostdin", "-loglevel", "error", "-y", "-i", &take.audio, "-af"]);
            let mut filter = format!("atrim={:.4}:{:.4},asetpts=PTS-STARTPTS", p.from - lead, p.to + tail);
            if (p.tempo - 1.0).abs() > 0.015 {
                filter.push_str(&format!(",atempo={:.4}", p.tempo));
            }
            cmd.arg(filter).args(["-ac", "1", "-ar"]).arg(RATE.to_string()).args(["-c:a", "pcm_s16le", "fitted.wav"]);
            let r = self.exec(cmd, |_| {})?;
            if !r.ok {
                return Err(Failure::new("mix_failed", r.errors));
            }
            let mut wav = WavReader::open(&self.dir.join("fitted.wav"))?;
            let long = wav.seconds();
            let mut samples = wav.read_mono(0.0, long)?;
            audio::fade_edges(&mut samples, (PIECE_FADE * RATE as f64) as usize);
            out.push(Placed { start: ((p.at - lead / p.tempo).max(0.0) * RATE as f64) as u64, samples, gain });
        }
        Ok(out)
    }

    fn finish(&mut self) -> Step<()> {
        self.show("mix", 93.0);
        self.mix()?;
        self.show("export", 97.0);
        let output = self.export()?;
        self.p.output = Some(output);
        self.save()?;
        for name in ["audio.wav", "vocals.wav", "music.wav", "voice16.wav", "fitted.wav", "dub.wav", "original.srt", "translated.srt"] {
            let _ = fs::remove_file(self.dir.join(name));
        }
        let _ = fs::remove_dir_all(self.dir.join("lines"));
        let _ = fs::remove_dir_all(self.dir.join("voices"));
        if let Some(media) = self.p.media.as_ref().filter(|m| self.p.is_link && m.starts_with(&self.dir)) {
            let _ = fs::remove_file(media);
        }
        Ok(())
    }

    fn mix(&mut self) -> Step<()> {
        let mut vocals = WavReader::open(&self.dir.join("vocals.wav"))?;
        let mut music = WavReader::open(&self.dir.join("music.wav"))?;
        let total = music.seconds();
        let voice = Self::loudness(&mut vocals)?;
        let back = Self::loudness(&mut music)?;
        let both: Vec<f32> = voice.iter().zip(&back).map(|(v, b)| v.hypot(*b)).collect();
        let sounds = [Sound::new(&voice, LEVEL_STEP), Sound::new(&both, LEVEL_STEP)];
        let mut starts: Vec<(usize, f64)> = Vec::new();
        let mut spans = Vec::new();
        let frames = |s: f64| (s.max(0.0) * RATE as f64) as u64;
        for (i, l) in self.p.lines.iter().enumerate().filter(|(_, l)| l.translated && !l.takes.is_empty()) {
            starts.push((i, l.start));
            let kept = |o: &&Line| !(o.translated && !o.takes.is_empty());
            let low = self.p.lines[..i].iter().rfind(kept).map_or(0.0, |o| o.end);
            let high = self.p.lines[i + 1..].iter().find(kept).map_or(total, |o| o.start);
            let (from, to) = sounds.iter().map(|s| s.spill((l.start, l.end), low, high)).fold((l.start, l.end), |a, b| (a.0.min(b.0), a.1.max(b.1)));
            spans.push(((from - GATE_PAD).max(0.0), to + GATE_PAD));
        }
        let room = RoomTone::new(&voice, &back, LEVEL_STEP, &spans);
        let gate = VoiceGate::new(spans.iter().map(|s| (frames(s.0), frames(s.1))).collect(), RATE as u64 / 25);
        let mut out = WavWriter::resume(&self.dir.join("dub.wav"), 2, RATE, 0)?;
        let block = RATE as usize * 10;
        let mut active: Vec<Placed> = Vec::new();
        let mut free: HashMap<usize, u64> = HashMap::new();
        let mut next = 0;
        let mut at = 0u64;
        while at < music.frames {
            self.check()?;
            self.show("mix", 93.0 + 4.0 * at as f64 / music.frames as f64);
            let end = at + block as u64;
            while next < starts.len() && frames(starts[next].1 - GATE_PAD) < end {
                let index = starts[next].0;
                let speaker = self.p.lines[index].speaker;
                let mut parts = self.placed(index, &mut vocals, total)?;
                let late = match (free.get(&speaker), parts.first()) {
                    (Some(&f), Some(p)) => f.saturating_sub(p.start).min(frames(LATEST_START)),
                    _ => 0,
                };
                parts.iter_mut().for_each(|p| p.start += late);
                if let Some(p) = parts.last() {
                    free.insert(speaker, p.start + p.samples.len() as u64);
                }
                active.extend(parts);
                next += 1;
            }
            let mut back = music.read(at, block)?;
            room.quiet(at, 2, RATE, &mut back);
            let voice = vocals.read(at, block)?;
            let playing: Vec<&Placed> = active.iter().collect();
            out.write(&audio::mix_block(at, 2, &back, &voice, &gate, &playing))?;
            active.retain(|p| p.start + p.samples.len() as u64 > end);
            at = end;
        }
        out.finish()?;
        Ok(())
    }

    fn streams(&self, media: &Path) -> Step<Streams> {
        let mut cmd = Command::new(self.tool("ffmpeg")?);
        cmd.args(["-nostdin", "-hide_banner", "-loglevel", "info", "-nostats", "-i"])
            .arg(media)
            .args(["-map", "0:V:0?", "-map", "0:a:0", "-map_metadata", "-1", "-c", "copy", "-t", "0", "-f", "null", "-"]);
        Ok(Streams::read(&self.exec(cmd, |_| {})?.errors))
    }

    fn export(&mut self) -> Step<PathBuf> {
        let lines = &self.p.lines;
        let original: Vec<(f64, f64, &str)> = lines.iter().map(|l| (l.start, l.end, l.text.as_str())).collect();
        let translated: Vec<(f64, f64, &str)> = lines
            .iter()
            .map(|l| (l.start, l.end, if l.translated { l.translation.as_str() } else if scripts::wordless(&l.text) { "" } else { l.text.as_str() }))
            .collect();
        for (name, entries) in [("original.srt", &original), ("translated.srt", &translated)] {
            fs::write(self.dir.join(name), plan::srt(entries)).map_err(|e| Failure::from(e.to_string()))?;
        }
        fs::create_dir_all(&self.p.output_dir).map_err(|e| Failure::new("output_failed", e.to_string()))?;
        let name = format!("{} ({})", plan::safe_file_name(&self.p.title), self.p.target.to_uppercase());
        let format = self.p.format;
        let output = free_path(&self.p.output_dir, &name, format.extension());
        let part = self.p.output_dir.join(format!(".katydid-{}.{}", self.p.id, format.extension()));
        let (from, to) = (plan::iso639_2(&self.p.language), plan::iso639_2(&self.p.target));
        let media = self.p.media.clone().ok_or_else(|| Failure::new("bad_media", "no video"))?;
        let streams = self.streams(&media)?;
        let total = WavReader::open(&self.dir.join("dub.wav"))?.seconds();
        let mut cmd = Command::new(self.tool("ffmpeg")?);
        cmd.current_dir(&self.dir)
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-nostats", "-progress", "pipe:1", "-y", "-i"])
            .arg(&media)
            .args(["-i", "dub.wav", "-i", "translated.srt", "-i", "original.srt"])
            .args(["-map", "0:V:0?", "-map", "1:a", "-map", "0:a:0", "-map", "2", "-map", "3"])
            .args(format.codecs(&streams))
            .args(["-metadata:s:a:0", &format!("language={to}"), "-metadata:s:a:0", "title=Katydid (AI)", "-metadata:s:a:0", "handler_name=Katydid (AI)"])
            .args(["-metadata:s:a:1", &format!("language={from}"), "-metadata:s:a:1", "title=Original", "-metadata:s:a:1", "handler_name=Original"])
            .args(["-metadata:s:s:0", &format!("language={to}"), "-metadata:s:s:1", &format!("language={from}")])
            .args(["-disposition:a:0", "default", "-disposition:a:1", "0", "-disposition:s:0", "0", "-disposition:s:1", "0"])
            .args(["-metadata", &format!("title={}", self.p.title), "-metadata", "comment=AI dubbing made with Katydid"])
            .arg(&part);
        let converts = streams.converts(format);
        let r = self.exec(cmd, |line| {
            let at = line.strip_prefix("out_time_us=").and_then(|t| t.parse::<f64>().ok()).filter(|_| converts && total > 0.0);
            if let Some(us) = at {
                self.desk().show(&self.p.id, "export", 97.0 + 2.9 * (us / 1e6 / total).clamp(0.0, 1.0));
            }
        });
        match r {
            Ok(r) if r.ok => {
                if format == Format::Mp4 {
                    export::subtitles_off(&part).map_err(|e| Failure::new("output_failed", e.to_string()))?;
                }
                fs::rename(&part, &output).map_err(|e| Failure::new("output_failed", e.to_string()))?;
                Ok(output)
            }
            other => {
                let _ = fs::remove_file(&part);
                Err(other.map_or_else(|e| e, |r| Failure::new("output_failed", r.errors)))
            }
        }
    }
}

pub fn missing_listener(state: &AppState) -> Option<ModelSpec> {
    let model = state.manifest.model(LISTENER)?;
    let installed = crate::worker::WorkerManager::new(state.data_dir.clone()).model_installed(model);
    (!installed).then(|| model.clone())
}

fn free_path(dir: &Path, name: &str, extension: &str) -> PathBuf {
    let mut path = dir.join(format!("{name}.{extension}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{name} {n}.{extension}"));
        n += 1;
    }
    path
}

fn level_out(sample: &mut [f32]) {
    let level = audio::voiced_rms(sample, RATE);
    if level > 0.0 {
        let gain = (0.12 / level).min(8.0);
        sample.iter_mut().for_each(|s| *s = (*s * gain).clamp(-0.98, 0.98));
    }
}

fn closest_voice<'a>(speaker: &Speaker, known: &'a [Speaker]) -> Option<&'a Speaker> {
    let own = speaker.pitch.unwrap_or(0.0);
    known
        .iter()
        .filter(|k| k.seconds >= OWN_VOICE_SECONDS)
        .filter(|k| match k.pitch {
            Some(p) if own > 0.0 => (p / own).log2().abs() < 0.35,
            _ => false,
        })
        .min_by(|a, b| {
            let far = |k: &Speaker| (k.pitch.unwrap_or(1.0) / own).log2().abs();
            far(a).total_cmp(&far(b))
        })
}

fn parse_study(reply: &str) -> (String, String) {
    let json = reply.find('{').and_then(|a| reply.rfind('}').map(|b| (a, b))).filter(|(a, b)| a < b);
    let v: Value = json.and_then(|(a, b)| serde_json::from_str(&reply[a..=b]).ok()).unwrap_or(Value::Null);
    let language: String = v["language"].as_str().unwrap_or("").trim().to_lowercase().chars().take(2).collect();
    let language = if language.len() == 2 && language.is_ascii() { language } else { "und".to_string() };
    let notes = match &v["notes"] {
        Value::String(s) => s.trim().to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    (language, notes.chars().take(900).collect())
}

fn media_problem(errors: &str) -> &'static str {
    match errors {
        e if e.contains("matches no streams") => "no_audio",
        e if e.contains("No space left") => "output_failed",
        _ => "bad_media",
    }
}

fn link_failure(errors: &str) -> Failure {
    let lower = errors.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    let code = if has(&["drm"]) {
        "link_drm"
    } else if has(&["not a bot", "log in", "login", "sign in", "private", "cookies", "members-only", "rate-limit"]) {
        "link_login"
    } else if has(&["unsupported url"]) {
        "link_unsupported"
    } else if has(&["video unavailable", "not available", "http error 404", "has been removed", "no video"]) {
        "link_unavailable"
    } else {
        "link_failed"
    };
    let last = errors.lines().rev().find(|l| l.starts_with("ERROR")).unwrap_or(errors);
    Failure::new(code, last)
}

#[cfg(test)]
mod tests {
    use super::super::Quality;
    use super::*;

    #[test]
    fn link_errors_tell_what_to_do() {
        let code = |e: &str| link_failure(e).code;
        assert_eq!(code("ERROR: [youtube] x: Sign in to confirm you're not a bot. Use --cookies"), "link_login");
        assert_eq!(code("ERROR: [generic] Unsupported URL: https://x"), "link_unsupported");
        assert_eq!(code("ERROR: [youtube] x: Video unavailable"), "link_unavailable");
        assert_eq!(code("ERROR: This video is DRM protected"), "link_drm");
        assert_eq!(code("ERROR: timed out"), "link_failed");
        assert_eq!(link_failure("WARNING: a\nERROR: b\nnoise").detail, "ERROR: b");
    }

    #[test]
    fn study_reply_is_read_even_when_wrapped() {
        let (l, n) = parse_study("```json\n{\"language\": \"EN\", \"notes\": \"Two friends.\"}\n```");
        assert_eq!((l.as_str(), n.as_str()), ("en", "Two friends."));
        assert_eq!(parse_study("I cannot").0, "und");
    }

    #[test]
    fn brief_speakers_borrow_only_a_similar_voice() {
        let s = |pitch: f32, seconds: f64| Speaker { pitch: Some(pitch), seconds, reference: Some(format!("{pitch}")), rate: 6.0, ..Default::default() };
        let known = [s(110.0, 20.0), s(210.0, 9.0), s(200.0, 0.7)];
        assert_eq!(closest_voice(&known[2], &known).unwrap().pitch, Some(210.0));
        assert!(closest_voice(&s(400.0, 1.0), &known).is_none());
    }

    #[test]
    fn quality_buys_more_attempts() {
        assert!(Quality::Fast.options() < Quality::Cinema.options());
        assert!(Quality::Cinema.best_separation() && !Quality::Balanced.best_separation());
    }
}
