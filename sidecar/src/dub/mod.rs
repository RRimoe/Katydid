pub mod audio;
mod awake;
pub mod captions;
mod export;
pub mod follow;
pub mod listener;
mod pipeline;
pub mod plan;
mod run;
pub mod scripts;
pub mod speakers;
pub mod timbre;
pub mod timing;
pub mod tools;
pub mod voice;

use crate::server::AppState;
use export::Format;
use plan::Line;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const RETRIES: u32 = 3;
const RETRY_PAUSE: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    Fast,
    Balanced,
    Cinema,
}

impl Quality {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "fast" => Some(Self::Fast),
            "balanced" => Some(Self::Balanced),
            "cinema" => Some(Self::Cinema),
            _ => None,
        }
    }

    pub fn options(self) -> usize {
        match self {
            Self::Fast => 1,
            Self::Balanced => 3,
            Self::Cinema => 5,
        }
    }

    pub fn rewrites(self) -> usize {
        match self {
            Self::Fast | Self::Balanced => 1,
            Self::Cinema => 2,
        }
    }

    pub fn takes(self) -> usize {
        match self {
            Self::Fast => 1,
            Self::Balanced => 3,
            Self::Cinema => 6,
        }
    }

    pub fn voices(self) -> usize {
        match self {
            Self::Fast => 2,
            Self::Balanced => 4,
            Self::Cinema => 6,
        }
    }

    pub fn likeness(self) -> f64 {
        match self {
            Self::Fast | Self::Balanced => 0.45,
            Self::Cinema => 0.6,
        }
    }

    pub fn worthwhile(self) -> f64 {
        match self {
            Self::Fast | Self::Balanced => 0.05,
            Self::Cinema => 0.02,
        }
    }

    pub fn best_separation(self) -> bool {
        self == Self::Cinema
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Queued,
    Running,
    Paused,
    Done,
    Failed,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Speaker {
    pub reference: Option<String>,
    pub seconds: f64,
    pub pitch: Option<f32>,
    pub rate: f64,
    #[serde(default)]
    pub native: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub start: f64,
    pub end: f64,
    pub heard: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub source: String,
    pub is_link: bool,
    pub target: String,
    pub quality: Quality,
    pub profile: String,
    pub output_dir: PathBuf,
    #[serde(default)]
    pub format: Format,
    pub created: u64,
    pub title: String,
    pub state: JobState,
    pub stage: String,
    pub percent: f64,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub media: Option<PathBuf>,
    #[serde(default)]
    pub separated: u64,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub context: String,
    #[serde(default)]
    pub heard: bool,
    #[serde(default)]
    pub spoken: String,
    #[serde(default)]
    pub worked: f64,
    #[serde(default)]
    pub speakers: Vec<Speaker>,
    #[serde(default)]
    pub lines: Vec<Line>,
    #[serde(default)]
    pub output: Option<PathBuf>,
    #[serde(default)]
    pub captions: bool,
    #[serde(default)]
    pub seconds: f64,
    #[serde(default)]
    pub parts: Vec<Part>,
}

impl Project {
    fn progress(&self) -> (u64, bool, usize, usize) {
        let translated = self.lines.iter().filter(|l| !l.options.is_empty()).count();
        let translated = translated + self.parts.iter().filter(|p| p.heard).count() + self.lines.iter().filter(|l| self.captions && l.translated).count();
        (self.separated, self.heard, translated, self.lines.iter().map(|l| l.tried).sum())
    }

    fn summary(&self) -> Value {
        json!({
            "id": self.id,
            "source": self.source,
            "target": self.target,
            "quality": self.quality,
            "format": self.format,
            "title": self.title,
            "state": self.state,
            "stage": self.stage,
            "percent": self.percent,
            "error": self.error,
            "detail": self.detail,
            "created": self.created,
            "language": self.language,
            "speakers": self.speakers.len(),
            "lines": self.lines.len(),
            "output": self.output,
        })
    }
}

#[derive(Debug)]
pub struct Failure {
    pub code: &'static str,
    pub detail: String,
}

impl Failure {
    pub fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self { code, detail: detail.into() }
    }

    fn may_pass(&self) -> bool {
        matches!(self.code, "internal" | "models_missing" | "download_failed" | "separation_failed" | "translation_failed" | "voice_failed" | "mix_failed")
    }
}

impl From<String> for Failure {
    fn from(detail: String) -> Self {
        Self { code: "internal", detail }
    }
}

pub struct DubManager {
    root: PathBuf,
    projects: Mutex<Vec<Project>>,
    stopping: Mutex<HashSet<String>>,
    running: Mutex<Option<String>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl DubManager {
    pub fn new(data_dir: &Path) -> Self {
        Self::in_folder(&data_dir.join("dubs"))
    }

    pub fn in_folder(root: &Path) -> Self {
        let mut projects: Vec<Project> = fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| fs::read_to_string(e.path().join("project.json")).ok())
            .filter_map(|t| serde_json::from_str(&t).ok())
            .collect();
        projects.sort_by(|a, b| a.created.cmp(&b.created).then_with(|| a.id.cmp(&b.id)));
        for p in &mut projects {
            if matches!(p.state, JobState::Running | JobState::Queued) {
                p.state = JobState::Paused;
            }
        }
        Self {
            root: root.to_path_buf(),
            projects: Mutex::new(projects),
            stopping: Mutex::new(HashSet::new()),
            running: Mutex::new(None),
        }
    }

    pub fn dir(&self, id: &str) -> PathBuf {
        self.root.join(id)
    }

    pub fn stopped(&self, id: &str) -> bool {
        lock(&self.stopping).contains(id)
    }

    fn save(&self, p: &Project) -> Result<(), String> {
        let dir = self.dir(&p.id);
        fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let text = serde_json::to_string_pretty(p).map_err(|e| e.to_string())?;
        let fresh = dir.join("project.json.new");
        fs::write(&fresh, text)
            .and_then(|_| fs::rename(&fresh, dir.join("project.json")))
            .map_err(|e| format!("project.json: {e}"))
    }

    pub fn store(&self, p: &Project) -> Result<(), String> {
        {
            let mut all = lock(&self.projects);
            let Some(slot) = all.iter_mut().find(|x| x.id == p.id) else {
                return Err("stopped".into());
            };
            *slot = p.clone();
        }
        self.save(p)
    }

    pub fn show(&self, id: &str, stage: &str, percent: f64) {
        if let Some(p) = lock(&self.projects).iter_mut().find(|x| x.id == id) {
            p.stage = stage.to_string();
            p.percent = percent.clamp(0.0, 100.0);
        }
    }

    pub fn list(&self, state: &AppState) -> Value {
        let jobs: Vec<Value> = lock(&self.projects).iter().rev().map(Project::summary).collect();
        let hw = state.hardware_now();
        let listener = pipeline::missing_listener(state).map_or(0, |m| m.size_bytes);
        let missing: serde_json::Map<String, Value> = tools::manifest()
            .targets
            .iter()
            .map(|t| {
                let size = |best| listener + tools::missing_bytes(&state.data_dir, best, &hw);
                (t.clone(), json!({ "fast": size(false), "balanced": size(false), "cinema": size(true) }))
            })
            .collect();
        let components: Vec<Value> = tools::manifest()
            .files
            .iter()
            .filter(|f| f.os.is_empty() || (f.os == hw.os && f.arch == hw.arch))
            .map(|f| json!({ "name": f.label, "license": f.license, "size_bytes": f.size_bytes, "installed": f.installed(&state.data_dir) }))
            .collect();
        json!({ "jobs": jobs, "components": components, "targets": tools::manifest().targets, "missing_bytes": missing })
    }

    pub fn create(&self, body: &Value, profile: String) -> Result<Project, String> {
        let text = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let source = text("source");
        let is_link = is_link(&source);
        if !is_link && !Path::new(&source).is_file() {
            return Err("bad_source".into());
        }
        let target = text("target");
        if !tools::target_supported(&target) {
            return Err("bad_target".into());
        }
        let quality = Quality::parse(&text("quality")).ok_or("bad_quality")?;
        let output_dir = PathBuf::from(text("output_dir"));
        if !output_dir.is_absolute() {
            return Err("bad_output_dir".into());
        }
        let format = Format::parse(&text("format")).ok_or("bad_format")?;
        self.add(source, target, quality, profile, (output_dir, format), false)
    }

    fn add(&self, source: String, target: String, quality: Quality, profile: String, (output_dir, format): (PathBuf, Format), captions: bool) -> Result<Project, String> {
        let is_link = is_link(&source);
        let title = if is_link {
            source.clone()
        } else {
            Path::new(&source).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
        };
        let created = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let mut all = lock(&self.projects);
        let mut id = format!("{created}");
        while all.iter().any(|p| p.id == id) {
            id.push('x');
        }
        let p = Project {
            id,
            source,
            is_link,
            target,
            quality,
            profile,
            output_dir,
            format,
            created,
            title,
            state: JobState::Queued,
            stage: "queued".into(),
            percent: 0.0,
            error: None,
            detail: None,
            media: None,
            separated: 0,
            language: String::new(),
            context: String::new(),
            heard: false,
            spoken: String::new(),
            worked: 0.0,
            speakers: Vec::new(),
            lines: Vec::new(),
            output: None,
            captions,
            seconds: 0.0,
            parts: Vec::new(),
        };
        self.save(&p)?;
        all.push(p.clone());
        Ok(p)
    }

    pub fn pause(&self, id: &str) -> bool {
        let mut all = lock(&self.projects);
        let Some(p) = all.iter_mut().find(|p| p.id == id) else { return false };
        match p.state {
            JobState::Running => {
                lock(&self.stopping).insert(id.to_string());
                true
            }
            JobState::Queued => {
                p.state = JobState::Paused;
                self.save(p).is_ok()
            }
            _ => false,
        }
    }

    pub fn resume(&self, id: &str) -> bool {
        let mut all = lock(&self.projects);
        let Some(p) = all.iter_mut().find(|p| p.id == id) else { return false };
        if !matches!(p.state, JobState::Paused | JobState::Failed) {
            return false;
        }
        p.state = JobState::Queued;
        p.error = None;
        p.detail = None;
        self.save(p).is_ok()
    }

    pub fn remove(&self, id: &str) -> bool {
        self.pause(id);
        let deadline = Instant::now() + Duration::from_secs(10);
        while lock(&self.running).as_deref() == Some(id) {
            if Instant::now() > deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let mut all = lock(&self.projects);
        let Some(i) = all.iter().position(|p| p.id == id) else { return false };
        let p = all.remove(i);
        fs::remove_dir_all(self.dir(&p.id)).is_ok()
    }

    pub fn stop_all(&self) {
        let ids: Vec<String> = lock(&self.projects).iter().map(|p| p.id.clone()).collect();
        for id in &ids {
            self.pause(id);
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while lock(&self.running).is_some() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn next(&self) -> Option<Project> {
        let mut running = lock(&self.running);
        if running.is_some() {
            return None;
        }
        let mut all = lock(&self.projects);
        let p = all.iter_mut().find(|p| p.state == JobState::Queued)?;
        p.state = JobState::Running;
        *running = Some(p.id.clone());
        lock(&self.stopping).remove(&p.id);
        Some(p.clone())
    }

    fn ids(&self) -> Vec<String> {
        lock(&self.projects).iter().map(|p| p.id.clone()).collect()
    }

    fn look<T>(&self, id: &str, see: impl FnOnce(&Project) -> T) -> Option<T> {
        lock(&self.projects).iter().find(|p| p.id == id).map(see)
    }

    fn settle(&self, id: &str) {
        self.pause(id);
        let deadline = Instant::now() + Duration::from_secs(10);
        while lock(&self.running).as_deref() == Some(id) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn queue(&self, id: &str) {
        if let Some(p) = lock(&self.projects).iter_mut().find(|p| p.id == id && p.state != JobState::Running) {
            p.state = JobState::Queued;
            p.error = None;
            p.detail = None;
        }
    }

    fn current(&self, id: &str) -> Option<Project> {
        lock(&self.projects).iter().find(|p| p.id == id).cloned()
    }

    fn rest(&self, id: &str, time: Duration) {
        let until = Instant::now() + time;
        while Instant::now() < until && !self.stopped(id) {
            thread::sleep(Duration::from_millis(200));
        }
    }

    fn finish(&self, id: &str, result: Result<(), Failure>) {
        let stopped = self.stopped(id);
        if let Some(p) = lock(&self.projects).iter_mut().find(|p| p.id == id) {
            match result {
                Ok(()) => {
                    p.state = JobState::Done;
                    p.stage = "done".into();
                    p.percent = 100.0;
                }
                Err(_) if stopped => p.state = JobState::Paused,
                Err(f) => {
                    eprintln!("katydid-sidecar: dub {id} failed ({}): {}", f.code, f.detail);
                    p.state = JobState::Failed;
                    p.error = Some(f.code.to_string());
                    p.detail = Some(f.detail.chars().take(600).collect());
                }
            }
            let _ = self.save(p);
        }
        lock(&self.stopping).remove(id);
        *lock(&self.running) = None;
    }
}

pub fn is_link(source: &str) -> bool {
    let lower = source.to_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://")) && !source.contains(char::is_whitespace)
}

fn persist(dub: &DubManager, project: Project, pause: Duration, run: impl Fn(Project) -> Result<(), Failure>) -> Result<(), Failure> {
    let id = project.id.clone();
    let mut now = project;
    let mut left = RETRIES;
    loop {
        let before = now.progress();
        let Err(f) = run(now) else { return Ok(()) };
        let again = dub.current(&id).filter(|_| f.may_pass() && !dub.stopped(&id));
        let Some(p) = again else { return Err(f) };
        left = if p.progress() > before { RETRIES } else { left };
        if left == 0 {
            return Err(f);
        }
        left -= 1;
        eprintln!("katydid-sidecar: dub {id} tries again ({}): {}", f.code, f.detail);
        dub.rest(&id, pause);
        if dub.stopped(&id) {
            return Err(f);
        }
        now = p;
    }
}

pub fn work(state: Arc<AppState>, captions: bool) {
    thread::spawn(move || {
        while let Some(project) = state.desk(captions).next() {
            let id = project.id.clone();
            let _awake = awake::Awake::hold();
            let result = persist(state.desk(captions), project, RETRY_PAUSE, |p| {
                let st = Arc::clone(&state);
                thread::spawn(move || {
                    let job = pipeline::Pipeline::new(st, p);
                    if captions { job.caption() } else { job.run() }
                })
                    .join()
                    .unwrap_or_else(|_| Err(Failure::new("internal", "the dubbing thread crashed")))
            });
            state.desk(captions).finish(&id, result);
        }
    });
}

pub fn handle(state: &Arc<AppState>, action: &str, body: &Value) -> (u16, Value) {
    let id = body.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let done = |ok: bool| if ok { (200, json!({ "ok": true })) } else { (409, json!({ "ok": false, "error": "not_possible" })) };
    match action {
        "" => {
            let profile = lock(&state.selected_profile).clone();
            match state.dub.create(body, profile) {
                Ok(p) => {
                    work(Arc::clone(state), false);
                    (202, json!({ "ok": true, "job": p.summary() }))
                }
                Err(e) => (400, json!({ "ok": false, "error": e })),
            }
        }
        "/pause" => done(state.dub.pause(id)),
        "/resume" => {
            let ok = state.dub.resume(id);
            work(Arc::clone(state), false);
            done(ok)
        }
        "/remove" => done(state.dub.remove(id)),
        _ => (404, json!({ "error": "Endpoint non trovato" })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("katydid-dub-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn request(source: &str) -> Value {
        json!({ "source": source, "target": "it", "quality": "balanced", "output_dir": std::env::temp_dir() })
    }

    #[test]
    fn only_web_links_and_existing_files_are_accepted() {
        assert!(is_link("https://youtu.be/abc?t=1") && is_link("HTTP://example.com/v"));
        for bad in ["--exec=rm", "file:///etc/passwd", "ftp://a/b", "https://a b", "", "example.com"] {
            assert!(!is_link(bad), "{bad}");
        }
        let m = DubManager::new(&data_dir("sources"));
        assert!(m.create(&request("/no/such/file.mp4"), "light".into()).is_err());
        let mut wrong = request("https://example.com/v");
        wrong["target"] = json!("xx");
        assert_eq!(m.create(&wrong, "light".into()).unwrap_err(), "bad_target");
        let mut relative = request("https://example.com/v");
        relative["output_dir"] = json!("Videos");
        assert_eq!(m.create(&relative, "light".into()).unwrap_err(), "bad_output_dir");
        let format = |name: &str| {
            let mut body = request("https://example.com/v");
            body["format"] = json!(name);
            m.create(&body, "light".into()).map(|p| p.format)
        };
        assert_eq!((format("mp4"), format("avi")), (Ok(Format::Mp4), Err("bad_format".into())));
        let mut saved = serde_json::to_value(m.create(&request("https://example.com/v"), "light".into()).unwrap()).unwrap();
        saved.as_object_mut().unwrap().remove("format");
        assert_eq!(serde_json::from_value::<Project>(saved).unwrap().format, Format::Mkv);
    }

    #[test]
    fn a_passing_problem_is_tried_again() {
        let dir = data_dir("retry");
        let m = DubManager::new(&dir);
        m.create(&request("https://example.com/a"), "light".into()).unwrap();
        let p = m.next().unwrap();
        let runs = std::cell::Cell::new(0);
        let go = |ok_at: u32, code: &'static str| {
            runs.set(0);
            let r = persist(&m, p.clone(), Duration::ZERO, |_| {
                runs.set(runs.get() + 1);
                if runs.get() == ok_at { Ok(()) } else { Err(Failure::new(code, "x")) }
            });
            (r.is_ok(), runs.get())
        };
        assert_eq!(go(3, "voice_failed"), (true, 3));
        assert_eq!(go(0, "voice_failed"), (false, 4));
        assert_eq!(go(0, "no_speech"), (false, 1));
        assert!(m.pause(&p.id));
        assert_eq!(go(0, "voice_failed"), (false, 1));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn jobs_run_one_at_a_time_and_survive_a_restart() {
        let dir = data_dir("queue");
        let m = DubManager::new(&dir);
        let a = m.create(&request("https://example.com/a"), "light".into()).unwrap();
        let b = m.create(&request("https://example.com/b"), "light".into()).unwrap();
        assert_ne!(a.id, b.id);
        let mut first = m.next().unwrap();
        assert_eq!(first.id, a.id);
        assert!(m.next().is_none());
        first.title = "Titolo".into();
        first.lines.push(Line { text: "Hi".into(), ..Default::default() });
        m.store(&first).unwrap();

        let again = DubManager::new(&dir);
        let all = lock(&again.projects).clone();
        assert_eq!(all.iter().map(|p| p.state).collect::<Vec<_>>(), [JobState::Paused, JobState::Paused]);
        assert_eq!((all[0].title.as_str(), all[0].lines.len()), ("Titolo", 1));
        assert!(again.resume(&a.id) && !again.resume(&a.id));

        assert!(m.pause(&a.id) && m.stopped(&a.id));
        m.finish(&a.id, Err(Failure::new("internal", "stopped")));
        assert_eq!(lock(&m.projects)[0].state, JobState::Paused);
        assert_eq!(m.next().unwrap().id, b.id);
        m.finish(&b.id, Err(Failure::new("no_speech", "x")));
        assert_eq!(lock(&m.projects)[1].error.as_deref(), Some("no_speech"));
        assert!(m.remove(&a.id) && !dir.join("dubs").join(&a.id).exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
