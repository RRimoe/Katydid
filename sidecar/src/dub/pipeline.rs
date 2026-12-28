use super::audio::{self, Placed, VoiceGate, WavReader, WavWriter};
use super::plan::{self, Line};
use super::run::{self, Finished};
use super::voice::VoiceWorker;
use super::{speakers, tools, Failure, Project, Speaker};
use crate::downloader::{self, DownloadProgress};
use crate::hardware::HardwareInfo;
use crate::manifest::ModelSpec;
use crate::server::{start_profile_download, AppState};
use crate::worker::{find_file_matching, find_file_recursive, runtime_library_near, stt_threads, ChatJob};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const LISTENER: &str = "parakeet-tdt-0.6b-v3";
const RATE: u32 = 44_100;
const SEPARATE_SECONDS: u64 = 120;
const SEPARATE_PAD: u64 = 1;
const LISTEN_SECONDS: f64 = 24.0;
const LISTEN_BATCH: usize = 6;
const REFERENCE_SECONDS: f64 = 10.0;
const OWN_VOICE_SECONDS: f64 = 2.0;
const CLEAR_ENOUGH: f64 = 0.8;
const CONTEXT_CHARS: usize = 6000;
const GATE_PAD: f64 = 0.1;

type Step<T> = Result<T, Failure>;

pub struct Pipeline {
    state: Arc<AppState>,
    p: Project,
    dir: PathBuf,
    hw: HardwareInfo,
}

impl Pipeline {
    pub fn new(state: Arc<AppState>, p: Project) -> Self {
        let dir = state.dub.dir(&p.id);
        let hw = state.hardware_now();
        Self { state, p, dir, hw }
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

    fn stopped(&self) -> bool {
        self.state.dub.stopped(&self.p.id)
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
        self.state.dub.show(&self.p.id, stage, percent);
    }

    fn save(&self) -> Step<()> {
        self.state.dub.store(&self.p).map_err(Failure::from)
    }

    fn exec(&self, cmd: Command, on_line: impl FnMut(&str)) -> Step<Finished> {
        let state = Arc::clone(&self.state);
        let id = self.p.id.clone();
        run::run(cmd, &move || state.dub.stopped(&id), on_line).map_err(Failure::from)
    }

    fn setup(&mut self) -> Step<()> {
        self.show("setup", 0.0);
        self.profile_models()?;
        let needed = tools::needed(&self.p.target, self.p.quality.best_separation(), self.p.is_link, &self.hw);
        if !needed.iter().any(|f| f.role == "ffmpeg") {
            return Err(Failure::new("unsupported_system", format!("{} {}", self.hw.os, self.hw.arch)));
        }
        let missing: Vec<_> = needed.into_iter().filter(|f| !f.installed(&self.state.data_dir)).collect();
        let listener = missing_listener(&self.state);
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
        self.save()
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
                return Ok(());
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
            .args(["-map", "0:a:0", "-vn", "-ac", "2", "-ar"])
            .arg(RATE.to_string())
            .args(["-c:a", "pcm_s16le"])
            .arg(&audio);
        let r = self.exec(cmd, |_| {})?;
        if !r.ok {
            let code = if r.errors.contains("matches no streams") { "no_audio" } else { "bad_media" };
            return Err(Failure::new(code, r.errors));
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
            .args(["-S", "res:1080,vcodec:h264,acodec:m4a", "-f", "bv*+ba/b", "--merge-output-format", "mp4/mkv"])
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
        let id = self.p.id.clone();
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
                state.dub.show(&id, "download", top / 10.0);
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
            let mut cmd = self.sherpa("sherpa-onnx-offline-source-separation")?;
            if self.p.quality.best_separation() {
                cmd.arg(format!("--uvr-model={}", self.relative(&self.tool("separate-best")?)));
            } else {
                let voices = self.tool("separate-fast")?;
                cmd.arg(format!("--spleeter-vocals={}", self.relative(&voices)))
                    .arg(format!("--spleeter-accompaniment={}", self.relative(&voices.with_file_name("accompaniment.fp16.onnx"))));
            }
            cmd.arg(format!("--num-threads={}", self.threads()))
                .args(["--input-wav=part.wav", "--output-vocals-wav=part-vocals.wav", "--output-accompaniment-wav=part-music.wav"]);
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
        let total = voice.seconds();
        let frame = 320usize;
        let mut levels = Vec::with_capacity((voice.frames / frame as u64) as usize + 1);
        let mut at = 0;
        while at < voice.frames {
            let block = voice.read(at, frame * 4096)?;
            at += block.len() as u64;
            let floats: Vec<f32> = block.iter().map(|&s| s as f32 / 32768.0).collect();
            levels.extend(floats.chunks(frame).map(audio::rms));
        }
        let chunks: Vec<(f64, f64)> = audio::quiet_cuts(&levels, 0.02, LISTEN_SECONDS)
            .into_iter()
            .filter(|(a, b)| levels[(a / 0.02) as usize..((b / 0.02) as usize).min(levels.len())].iter().any(|&l| l > 0.004))
            .collect();
        let mut words = Vec::new();
        for (n, batch) in chunks.chunks(LISTEN_BATCH).enumerate() {
            self.show("listen", 22.0 + 5.0 * (n * LISTEN_BATCH) as f64 / chunks.len() as f64);
            let mut names = Vec::new();
            for (i, (start, end)) in batch.iter().enumerate() {
                let samples = voice.read((start * 16000.0) as u64, ((end - start) * 16000.0) as usize)?;
                let name = format!("listen{i}.wav");
                let mut w = WavWriter::resume(&self.dir.join(&name), 1, 16000, 0)?;
                w.write(&samples)?;
                w.finish()?;
                names.push(name);
            }
            for (result, (start, _)) in self.transcribe(&names)?.iter().zip(batch) {
                words.extend(plan::words_from_asr(result, *start));
            }
            for name in &names {
                let _ = fs::remove_file(self.dir.join(name));
            }
        }
        if words.is_empty() {
            return Err(Failure::new("no_speech", "no words were recognized"));
        }
        self.show("listen", 27.0);
        let mut lines = plan::build_lines(&words);
        let voices = self.voices(&lines)?;
        let seconds: Vec<f64> = lines.iter().map(Line::seconds).collect();
        for (line, speaker) in lines.iter_mut().zip(speakers::group(&voices, &seconds)) {
            line.speaker = speaker;
        }
        let mut lines = plan::merge_short(lines);
        let count = plan::compact_speakers(&mut lines);
        self.p.lines = lines;
        self.p.speakers = vec![Speaker { rate: plan::default_rate(&self.p.target), ..Default::default() }; count];
        self.references(total)?;
        self.p.heard = true;
        self.save()
    }

    fn voices(&self, lines: &[Line]) -> Step<Vec<Option<Vec<f32>>>> {
        let spans: Vec<(f64, f64)> = lines.iter().map(|l| (l.start, l.end)).collect();
        let text = serde_json::to_string(&spans).map_err(|e| Failure::from(e.to_string()))?;
        fs::write(self.dir.join("spans.json"), text).map_err(|e| Failure::from(e.to_string()))?;
        let exe = std::env::current_exe().map_err(|e| Failure::from(e.to_string()))?;
        let mut cmd = Command::new(exe);
        cmd.current_dir(&self.dir)
            .arg(speakers::WORKER_ARG)
            .arg(self.sherpa_library()?)
            .arg(self.tool("speakers")?)
            .arg(self.threads().to_string())
            .args(["voice16.wav", "spans.json"]);
        let r = self.exec(cmd, |_| {})?;
        let _ = fs::remove_file(self.dir.join("spans.json"));
        let voices = speakers::parse_output(&r.output);
        if !r.ok || voices.len() != lines.len() {
            return Err(Failure::new("internal", format!("{} of {} voices compared. {}", voices.len(), lines.len(), r.errors)));
        }
        Ok(voices)
    }

    fn transcribe(&self, names: &[String]) -> Step<Vec<Value>> {
        let model = self.state.manifest.model(LISTENER).ok_or_else(|| Failure::new("models_missing", LISTENER))?;
        let dir = self.state.data_dir.join("models").join(&model.extract_dir);
        let find = |prefix: &str| find_file_matching(&dir, prefix, ".onnx").ok_or_else(|| Failure::new("models_missing", prefix.to_string()));
        let tokens = find_file_recursive(&dir, "tokens.txt").ok_or_else(|| Failure::new("models_missing", "tokens.txt"))?;
        let mut cmd = self.sherpa("sherpa-onnx-offline")?;
        cmd.arg(format!("--tokens={}", self.relative(&tokens)))
            .arg(format!("--encoder={}", self.relative(&find("encoder")?)))
            .arg(format!("--decoder={}", self.relative(&find("decoder")?)))
            .arg(format!("--joiner={}", self.relative(&find("joiner")?)))
            .arg("--model-type=nemo_transducer")
            .arg(format!("--num-threads={}", stt_threads("parakeet", self.hw.cpu_cores)))
            .args(names);
        let r = self.exec(cmd, |_| {})?;
        let results: Vec<Value> = r
            .output
            .iter()
            .filter(|l| l.starts_with('{'))
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        if !r.ok || results.len() != names.len() {
            return Err(Failure::new("internal", format!("{} of {} transcribed. {}", results.len(), names.len(), r.errors)));
        }
        Ok(results)
    }

    fn references(&mut self, total: f64) -> Step<()> {
        let mut vocals = WavReader::open(&self.dir.join("vocals.wav"))?;
        let mut music = WavReader::open(&self.dir.join("music.wav"))?;
        fs::create_dir_all(self.dir.join("voices")).map_err(|e| Failure::from(e.to_string()))?;
        for index in 0..self.p.speakers.len() {
            self.check()?;
            let mut scored: Vec<(f64, f64, f64)> = Vec::new();
            let mut spoken = 0.0;
            for l in self.p.lines.iter().filter(|l| l.speaker == index) {
                let seconds = l.seconds().min(REFERENCE_SECONDS);
                spoken += l.seconds();
                let voice = audio::rms(&vocals.read_mono(l.start, seconds)?);
                let noise = audio::rms(&music.read_mono(l.start, seconds)?);
                let clean = (voice / (voice + noise).max(1e-6)) as f64;
                scored.push((seconds.min(6.0) * (0.3 + clean), l.start, seconds));
            }
            scored.sort_by(|a, b| b.0.total_cmp(&a.0));
            let mut sample: Vec<f32> = Vec::new();
            for (_, start, seconds) in scored {
                let have = sample.len() as f64 / RATE as f64;
                if have >= 5.0 || have + seconds > REFERENCE_SECONDS + 0.5 {
                    break;
                }
                let piece = vocals.read_mono((start - 0.05).max(0.0), (seconds + 0.15).min(total))?;
                sample.extend_from_slice(audio::trim_silence(&piece, RATE));
                sample.extend(std::iter::repeat_n(0.0, RATE as usize / 8));
            }
            let level = audio::voiced_rms(&sample, RATE);
            if level > 0.0 {
                let gain = (0.12 / level).min(8.0);
                sample.iter_mut().for_each(|s| *s = (*s * gain).clamp(-0.98, 0.98));
            }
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
        let heard = plan::detect_language(&spoken.join(" "));
        if heard == Some(self.p.target.as_str()) {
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
            Some(code) => code.to_string(),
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
            let options = self.versions(i, None)?;
            let line = &self.p.lines[i];
            let rate = self.p.speakers[line.speaker].rate;
            let choice = plan::best_option(&options, line.seconds(), plan::room_after(&self.p.lines, i, wav), rate);
            let line = &mut self.p.lines[i];
            line.translated = choice.is_some();
            line.translation = choice.map(|c| options[c].clone()).unwrap_or_default();
            line.options = if options.is_empty() { vec![String::new()] } else { options };
            self.save()?;
        }
        if !self.p.lines.iter().any(|l| l.translated) {
            return Err(Failure::new("translation_failed", "no line could be translated"));
        }
        Ok(())
    }

    fn versions(&self, index: usize, too_long: Option<(&str, f64)>) -> Step<Vec<String>> {
        let line = &self.p.lines[index];
        let target = plan::language_name(&self.p.target);
        let wanted = self.p.quality.options();
        let rate = self.p.speakers[line.speaker].rate;
        let chars = |seconds: f64| ((seconds * rate * plan::chars_per_syllable(&self.p.target)) as usize).max(4);
        let system = format!(
            "You write dubbing scripts in {target}. A voice actor will speak your text over the original video, in the same time as the original line. \
             Translate the meaning, not word by word, the way a native speaker would really say it. Keep names, register and emotion. \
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
        let fits = chars(line.seconds());
        match too_long {
            None if wanted == 1 => user.push_str(&format!("Write one {target} translation of about {fits} characters.")),
            None => user.push_str(&format!(
                "Write {wanted} different {target} translations, one per line, numbered. The first is the most natural; the others say the same with a \
                 different length, all close to {fits} characters."
            )),
            Some((text, seconds)) => user.push_str(&format!(
                "This {target} version is too long: \"{text}\". It takes {seconds:.1} seconds instead of {:.1}. Write {} shorter {target} versions, one per \
                 line, numbered, with the same meaning and at most {} characters each.",
                line.seconds(),
                wanted.max(2),
                ((text.chars().count() as f64) * line.seconds() / seconds) as usize
            )),
        }
        let reply = self.ask(&system, &user, 60 + wanted.max(2) * 220, if wanted == 1 { 0.2 } else { 0.5 })?;
        Ok(plan::parse_options(&reply, &line.text, wanted.max(2)).into_iter().take(wanted.max(2)).collect())
    }

    fn speak(&mut self) -> Step<()> {
        self.show("voice", 55.0);
        fs::create_dir_all(self.dir.join("lines")).map_err(|e| Failure::from(e.to_string()))?;
        let total = WavReader::open(&self.dir.join("audio.wav"))?.seconds();
        let mut worker = self.voice_worker()?;
        let todo: Vec<usize> = (0..self.p.lines.len()).filter(|&i| self.p.lines[i].translated).collect();
        for (n, &i) in todo.iter().enumerate() {
            self.check()?;
            self.show("voice", 55.0 + 33.0 * n as f64 / todo.len() as f64);
            if self.p.lines[i].audio.is_none() {
                self.speak_line(&mut worker, i, total)?;
                self.save()?;
            }
        }
        for take in 1..self.p.quality.takes() {
            self.verify(&todo)?;
            let unclear: Vec<usize> = todo.iter().copied().filter(|&i| self.p.lines[i].match_score.is_some_and(|s| s < CLEAR_ENOUGH)).collect();
            for (n, &i) in unclear.iter().enumerate() {
                self.check()?;
                self.show("check", 88.0 + 5.0 * n as f64 / unclear.len() as f64);
                self.retake(&mut worker, i, take)?;
                self.save()?;
            }
        }
        Ok(())
    }

    fn sherpa_library(&self) -> Step<PathBuf> {
        let binary = self.sherpa("sherpa-onnx-offline")?;
        runtime_library_near(Path::new(binary.get_program()), crate::tts::C_API_LIBRARY)
            .ok_or_else(|| Failure::new("models_missing", crate::tts::C_API_LIBRARY))
    }

    fn voice_worker(&self) -> Step<VoiceWorker> {
        let library = self.sherpa_library()?;
        let model = self.state.data_dir.join("models/dub/pocket").join(&self.p.target);
        VoiceWorker::spawn(&library, &model, self.threads().min(4), &|| self.stopped()).map_err(|e| Failure::new("voice_failed", e))
    }

    fn say(&self, worker: &mut VoiceWorker, index: usize, text: &str, seed: u32) -> Step<(u32, Vec<f32>)> {
        let line = &self.p.lines[index];
        let reference = self.p.speakers[line.speaker].reference.as_deref().unwrap_or("voices/0.wav");
        let expected = plan::estimate_seconds(text, self.p.speakers[line.speaker].rate);
        let longest = expected * 2.2 + 1.0;
        let shortest = plan::shortest_seconds(text);
        let tail = plan::tail_after_end(expected);
        let mut text = text.to_string();
        if !text.ends_with(['.', '!', '?', '…']) {
            text.push('.');
        }
        let mut problem = "no sound".to_string();
        let mut hurried: Option<(u32, Vec<f32>)> = None;
        for retry in 0..3 {
            self.check()?;
            match worker.say(&text, &self.dir.join(reference), seed * 10 + retry, tail, longest + tail + 0.5, &|| self.stopped()) {
                Ok((rate, samples)) => {
                    let speech = audio::trim_silence(&samples, rate).to_vec();
                    let seconds = speech.len() as f64 / rate as f64;
                    if seconds > shortest && seconds < longest {
                        return Ok((rate, speech));
                    }
                    if seconds > 0.15 && seconds < longest && hurried.as_ref().is_none_or(|(_, h)| speech.len() > h.len()) {
                        hurried = Some((rate, speech));
                    }
                    problem = format!("{seconds:.1} s of sound for {expected:.1} s of text");
                }
                Err(e) if e.contains("voice worker") => {
                    problem = e;
                    *worker = self.voice_worker()?;
                }
                Err(e) => problem = e,
            }
        }
        hurried.ok_or_else(|| Failure::new("voice_failed", problem))
    }

    fn speak_line(&mut self, worker: &mut VoiceWorker, index: usize, total: f64) -> Step<()> {
        let slot = self.p.lines[index].seconds();
        let speaker = self.p.lines[index].speaker;
        let room = plan::room_after(&self.p.lines, index, total);
        let mut text = self.p.lines[index].translation.clone();
        let mut tried = vec![text.clone()];
        let mut best: Option<(f64, String, u32, Vec<f32>)> = None;
        for rewrite in 0..=self.p.quality.rewrites() {
            let (rate, speech) = match self.say(worker, index, &text, 1) {
                Ok(s) => s,
                Err(e) if self.stopped() => return Err(e),
                Err(e) if best.is_none() && rewrite == self.p.quality.rewrites() => {
                    eprintln!("katydid-sidecar: dub line {index} keeps the original voice: {}", e.detail);
                    self.p.lines[index].translated = false;
                    return Ok(());
                }
                Err(_) => continue,
            };
            let seconds = speech.len() as f64 / rate as f64;
            let pace = &mut self.p.speakers[speaker].rate;
            *pace = plan::updated_rate(*pace, &text, seconds);
            let pace = *pace;
            let cost = plan::misfit(seconds, slot, room);
            if best.as_ref().is_none_or(|b| cost < b.0) {
                best = Some((cost, text.clone(), rate, speech));
            }
            if !plan::needs_shorter(seconds, slot, room) || rewrite == self.p.quality.rewrites() {
                break;
            }
            let mut fresh = self.versions(index, Some((&text, seconds)))?;
            fresh.extend(self.p.lines[index].options.iter().cloned());
            fresh.retain(|o| !o.is_empty() && !tried.contains(o));
            let Some(choice) = plan::best_option(&fresh, slot, room, pace) else { break };
            text = fresh.swap_remove(choice);
            tried.push(text.clone());
        }
        if let Some((_, text, rate, speech)) = best {
            self.keep(index, text, rate, &speech, room)?;
        }
        Ok(())
    }

    fn keep(&mut self, index: usize, text: String, rate: u32, speech: &[f32], room: f64) -> Step<()> {
        let name = format!("lines/{index:05}.wav");
        fs::write(self.dir.join(&name), crate::tts::encode_wav_i16(speech, rate)).map_err(|e| Failure::from(e.to_string()))?;
        let line = &mut self.p.lines[index];
        line.translation = text;
        line.audio = Some(name);
        line.audio_seconds = speech.len() as f64 / rate as f64;
        line.tempo = plan::tempo_for(line.audio_seconds, line.seconds(), room);
        line.match_score = None;
        Ok(())
    }

    fn verify(&mut self, todo: &[usize]) -> Step<()> {
        let fresh: Vec<usize> = todo
            .iter()
            .copied()
            .filter(|&i| self.p.lines[i].audio.is_some() && self.p.lines[i].match_score.is_none())
            .collect();
        for batch in fresh.chunks(40) {
            self.check()?;
            let names: Vec<String> = batch.iter().filter_map(|&i| self.p.lines[i].audio.clone()).collect();
            let heard = self.transcribe(&names)?;
            for (&i, h) in batch.iter().zip(&heard) {
                let line = &mut self.p.lines[i];
                line.match_score = Some(plan::similarity(&line.translation, h["text"].as_str().unwrap_or("")));
            }
            self.save()?;
        }
        Ok(())
    }

    fn retake(&mut self, worker: &mut VoiceWorker, index: usize, take: usize) -> Step<()> {
        let old = self.p.lines[index].clone();
        let (rate, speech) = match self.say(worker, index, &old.translation, 1 + take as u32) {
            Ok(s) => s,
            Err(e) if self.stopped() => return Err(e),
            Err(_) => return Ok(()),
        };
        let name = "lines/take.wav".to_string();
        fs::write(self.dir.join(&name), crate::tts::encode_wav_i16(&speech, rate)).map_err(|e| Failure::from(e.to_string()))?;
        let heard = self.transcribe(std::slice::from_ref(&name))?;
        let _ = fs::remove_file(self.dir.join(&name));
        let score = plan::similarity(&old.translation, heard[0]["text"].as_str().unwrap_or(""));
        if score > old.match_score.unwrap_or(0.0) {
            let total = WavReader::open(&self.dir.join("audio.wav"))?.seconds();
            let room = plan::room_after(&self.p.lines, index, total);
            self.keep(index, old.translation, rate, &speech, room)?;
            self.p.lines[index].match_score = Some(score);
        }
        Ok(())
    }

    fn fitted(&self, line: &Line, vocals: &mut WavReader, start: f64) -> Step<Placed> {
        let name = line.audio.as_deref().unwrap_or_default();
        let mut cmd = Command::new(self.tool("ffmpeg")?);
        cmd.current_dir(&self.dir)
            .args(["-nostdin", "-loglevel", "error", "-y", "-i", name, "-af"])
            .arg(format!("atempo={:.4}", line.tempo))
            .args(["-ac", "1", "-ar"])
            .arg(RATE.to_string())
            .args(["-c:a", "pcm_s16le", "fitted.wav"]);
        let r = self.exec(cmd, |_| {})?;
        if !r.ok {
            return Err(Failure::new("mix_failed", r.errors));
        }
        let mut wav = WavReader::open(&self.dir.join("fitted.wav"))?;
        let seconds = wav.seconds();
        let samples = wav.read_mono(0.0, seconds)?;
        let original = audio::voiced_rms(&vocals.read_mono(line.start, line.seconds())?, RATE);
        let level = audio::voiced_rms(&samples, RATE);
        let gain = if original > 0.002 && level > 0.0 { (original / level).clamp(0.2, 4.0) } else { 1.0 };
        Ok(Placed { start: (start * RATE as f64) as u64, samples, gain })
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
        let mut free: HashMap<usize, f64> = HashMap::new();
        let mut starts: Vec<(usize, f64)> = Vec::new();
        let mut spans = Vec::new();
        let frames = |s: f64| (s.max(0.0) * RATE as f64) as u64;
        for (i, l) in self.p.lines.iter().enumerate().filter(|(_, l)| l.translated && l.audio.is_some()) {
            let start = free.get(&l.speaker).map_or(l.start, |f| l.start.max(f + 0.04)).min(l.start + 0.6);
            free.insert(l.speaker, start + l.audio_seconds / l.tempo.max(0.5));
            starts.push((i, start));
            spans.push((frames(l.start - GATE_PAD), frames(l.end + GATE_PAD)));
        }
        let gate = VoiceGate::new(spans, RATE as u64 / 25);
        let mut out = WavWriter::resume(&self.dir.join("dub.wav"), 2, RATE, 0)?;
        let block = RATE as usize * 10;
        let mut active: Vec<Placed> = Vec::new();
        let mut next = 0;
        let mut at = 0u64;
        while at < music.frames {
            self.check()?;
            self.show("mix", 93.0 + 4.0 * at as f64 / music.frames as f64);
            let end = at + block as u64;
            while next < starts.len() && frames(starts[next].1) < end {
                let (i, start) = starts[next];
                active.push(self.fitted(&self.p.lines[i], &mut vocals, start)?);
                next += 1;
            }
            let back = music.read(at, block)?;
            let voice = vocals.read(at, block)?;
            let playing: Vec<&Placed> = active.iter().collect();
            out.write(&audio::mix_block(at, 2, &back, &voice, &gate, &playing))?;
            active.retain(|p| p.start + p.samples.len() as u64 > end);
            at = end;
        }
        out.finish()?;
        Ok(())
    }

    fn export(&mut self) -> Step<PathBuf> {
        let lines = &self.p.lines;
        let original: Vec<(f64, f64, &str)> = lines.iter().map(|l| (l.start, l.end, l.text.as_str())).collect();
        let translated: Vec<(f64, f64, &str)> = lines
            .iter()
            .map(|l| (l.start, l.end, if l.translated { l.translation.as_str() } else { l.text.as_str() }))
            .collect();
        for (name, entries) in [("original.srt", &original), ("translated.srt", &translated)] {
            fs::write(self.dir.join(name), plan::srt(entries)).map_err(|e| Failure::from(e.to_string()))?;
        }
        fs::create_dir_all(&self.p.output_dir).map_err(|e| Failure::new("output_failed", e.to_string()))?;
        let name = format!("{} ({})", plan::safe_file_name(&self.p.title), self.p.target.to_uppercase());
        let output = free_path(&self.p.output_dir, &name);
        let part = self.p.output_dir.join(format!(".katydid-{}.mkv", self.p.id));
        let (from, to) = (plan::iso639_2(&self.p.language), plan::iso639_2(&self.p.target));
        let mut cmd = Command::new(self.tool("ffmpeg")?);
        cmd.current_dir(&self.dir)
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(self.p.media.as_ref().ok_or_else(|| Failure::new("bad_media", "no video"))?)
            .args(["-i", "dub.wav", "-i", "translated.srt", "-i", "original.srt"])
            .args(["-map", "0:V:0?", "-map", "1:a", "-map", "0:a:0", "-map", "2", "-map", "3"])
            .args(["-c", "copy", "-c:a:0", "aac", "-b:a:0", "192k", "-c:s", "srt"])
            .args(["-metadata:s:a:0", &format!("language={to}"), "-metadata:s:a:0", "title=Katydid (AI)"])
            .args(["-metadata:s:a:1", &format!("language={from}"), "-metadata:s:a:1", "title=Original"])
            .args(["-metadata:s:s:0", &format!("language={to}"), "-metadata:s:s:1", &format!("language={from}")])
            .args(["-disposition:a:0", "default", "-disposition:a:1", "0", "-disposition:s:0", "0", "-disposition:s:1", "0"])
            .args(["-metadata", &format!("title={}", self.p.title), "-metadata", "comment=AI dubbing made with Katydid"])
            .arg(&part);
        let r = self.exec(cmd, |_| {});
        match r {
            Ok(r) if r.ok => {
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

fn free_path(dir: &Path, name: &str) -> PathBuf {
    let mut path = dir.join(format!("{name}.mkv"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{name} {n}.mkv"));
        n += 1;
    }
    path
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
        let s = |pitch: f32, seconds: f64| Speaker { pitch: Some(pitch), seconds, reference: Some(format!("{pitch}")), rate: 6.0 };
        let known = [s(110.0, 20.0), s(210.0, 9.0), s(200.0, 1.0)];
        assert_eq!(closest_voice(&known[2], &known).unwrap().pitch, Some(210.0));
        assert!(closest_voice(&s(400.0, 1.0), &known).is_none());
    }

    #[test]
    fn quality_buys_more_attempts() {
        assert!(Quality::Fast.options() < Quality::Cinema.options());
        assert!(Quality::Cinema.best_separation() && !Quality::Balanced.best_separation());
    }
}
