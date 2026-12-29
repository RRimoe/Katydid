use super::follow::{Follower, Track};
use super::pipeline::prepared_until;
use super::{is_link, lock, tools, work, DubManager, JobState, Project, Quality};
use crate::server::AppState;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::{Arc, Mutex};

const LEAD: f64 = 30.0;
const CAUTION: f64 = 0.85;
const SHOWN_BEFORE: f64 = 8.0;
const SHOWN_AFTER: f64 = 20.0;
const TARGETS: [&str; 10] = ["it", "en", "es", "fr", "de", "pt", "zh-CN", "zh-TW", "ja", "ko"];

#[derive(Default)]
struct Ear {
    id: String,
    track: Option<Arc<Track>>,
    follower: Follower,
    playhead: f64,
    pace: f64,
}

pub struct Captions {
    pub jobs: DubManager,
    ear: Mutex<Ear>,
    starting: Mutex<()>,
}

pub fn wait(prepared: f64, seconds: f64, pace: f64) -> Option<f64> {
    let need = (seconds * (1.0 - pace * CAUTION)).max(LEAD).min(seconds);
    if prepared >= need {
        return Some(0.0);
    }
    (pace > 0.0).then(|| (need - prepared) / pace)
}

impl Captions {
    pub fn new(data_dir: &Path) -> Self {
        Self { jobs: DubManager::in_folder(&data_dir.join("captions")), ear: Mutex::new(Ear::default()), starting: Mutex::new(()) }
    }

    pub fn follow(&self, id: &str, track: Track) {
        let mut ear = lock(&self.ear);
        if ear.id == id {
            ear.track = Some(Arc::new(track));
        }
    }

    pub fn playhead(&self) -> f64 {
        lock(&self.ear).playhead
    }

    pub fn paced(&self, pace: f64) {
        lock(&self.ear).pace = pace;
    }

    fn start(&self, body: &Value, profile: String) -> Result<(), String> {
        let _one = lock(&self.starting);
        let text = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let (source, target) = (text("source"), text("target"));
        if !is_link(&source) && !Path::new(&source).is_file() {
            return Err("bad_source".into());
        }
        if !TARGETS.contains(&target.as_str()) {
            return Err("bad_target".into());
        }
        let mut kept = None;
        for p in lock(&self.jobs.projects).iter() {
            if p.source == source && p.target == target && p.profile == profile {
                kept = Some(p.id.clone());
            }
        }
        for id in self.jobs.ids().into_iter().filter(|id| Some(id) != kept.as_ref()) {
            if !self.jobs.remove(&id) {
                return Err("internal".into());
            }
        }
        let id = match kept {
            Some(id) => {
                self.jobs.settle(&id);
                self.jobs.queue(&id);
                id
            }
            None => self.jobs.add(source, target, Quality::Fast, profile, Default::default(), true)?.id,
        };
        *lock(&self.ear) = Ear { id, ..Default::default() };
        Ok(())
    }

    fn stop(&self) {
        for id in self.jobs.ids() {
            self.jobs.pause(&id);
        }
        *lock(&self.ear) = Ear::default();
    }

    fn state(&self) -> Value {
        let (id, playhead, pace) = {
            let ear = lock(&self.ear);
            (ear.id.clone(), ear.playhead, ear.pace)
        };
        let Some(p) = self.jobs.current(&id) else { return json!({ "job": null }) };
        let prepared = prepared_until(&p, playhead);
        let left = if p.state == JobState::Done { Some(0.0) } else { wait(prepared - playhead, p.seconds - playhead, pace) };
        let left = left.filter(|_| !p.parts.is_empty());
        json!({
            "job": p.summary(),
            "seconds": p.seconds,
            "prepared": prepared,
            "ready": left == Some(0.0),
            "wait": left,
        })
    }

    fn hear(&self, pcm: &[u8]) -> Value {
        let samples: Vec<f32> = pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
        let mut guard = lock(&self.ear);
        let ear = &mut *guard;
        if let Some(track) = &ear.track {
            ear.follower.feed(track, &samples);
        }
        let at = ear.follower.position();
        if let Some(at) = at {
            ear.playhead = at;
        }
        let (state, speed, playhead, id) = (ear.follower.state, ear.follower.speed(), ear.playhead, ear.id.clone());
        drop(guard);
        let (lines, prepared) = self.jobs.look(&id, |p| (near(p, playhead), prepared_until(p, playhead))).unwrap_or_default();
        json!({ "state": state.name(), "position": at, "speed": speed, "prepared": prepared, "lines": lines })
    }
}

fn near(p: &Project, at: f64) -> Vec<Value> {
    p.lines
        .iter()
        .filter(|l| l.translated && l.end > at - SHOWN_BEFORE && l.start < at + SHOWN_AFTER)
        .map(|l| json!({ "start": l.start, "end": l.end, "text": l.text, "translation": l.translation }))
        .collect()
}

pub fn status(state: &AppState) -> Value {
    let mut out = state.captions.state();
    let hw = state.hardware_now();
    out["missing_bytes"] = json!(tools::missing_for_captions(&state.data_dir, &hw) + super::pipeline::missing_listener(state).map_or(0, |m| m.size_bytes));
    out
}

pub fn handle(state: &Arc<AppState>, action: &str, raw: &[u8]) -> (u16, Value) {
    match action {
        "/start" => {
            let body = serde_json::from_slice(raw).unwrap_or_default();
            let profile = lock(&state.selected_profile).clone();
            match state.captions.start(&body, profile) {
                Ok(()) => {
                    work(Arc::clone(state), true);
                    (202, json!({ "ok": true }))
                }
                Err(e) => (400, json!({ "ok": false, "error": e })),
            }
        }
        "/stop" => {
            state.captions.stop();
            (200, json!({ "ok": true }))
        }
        "/hear" => (200, state.captions.hear(raw)),
        _ => (404, json!({ "error": "Endpoint non trovato" })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dub::plan::Line;
    use crate::dub::Part;
    use std::fs;

    #[test]
    fn a_slow_computer_prepares_more_before_starting() {
        assert_eq!(wait(30.0, 3600.0, 3.0), Some(0.0));
        assert_eq!(wait(10.0, 3600.0, 2.0), Some(10.0));
        let slow = wait(100.0, 1000.0, 0.5).unwrap();
        assert!((940.0..960.0).contains(&slow), "{slow}");
        assert_eq!(wait(12.0, 12.0, 0.1), Some(0.0));
        assert_eq!(wait(0.0, 600.0, 0.0), None);
    }

    #[test]
    fn the_same_link_keeps_what_was_prepared() {
        let dir = std::env::temp_dir().join(format!("katydid-captions-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let c = Captions::new(&dir);
        let ask = |s: &str, t: &str| c.start(&json!({ "source": s, "target": t }), "light".into());
        assert_eq!(ask("file:///etc/passwd", "it").unwrap_err(), "bad_source");
        assert_eq!(ask("https://example.com/a", "xx").unwrap_err(), "bad_target");
        ask("https://example.com/a", "it").unwrap();
        let mut p = c.jobs.next().unwrap();
        p.seconds = 60.0;
        p.parts = vec![Part { start: 0.0, end: 20.0, heard: true }, Part { start: 20.0, end: 60.0, heard: false }];
        p.lines = vec![
            Line { start: 1.0, end: 3.0, text: "Hi".into(), translation: "Ciao".into(), translated: true, ..Default::default() },
            Line { start: 9.0, end: 12.0, text: "Bye".into(), ..Default::default() },
        ];
        c.jobs.store(&p).unwrap();
        assert_eq!((prepared_until(&p, 0.0), prepared_until(&p, 13.0), prepared_until(&p, 25.0)), (9.0, 20.0, 25.0));
        let heard = c.hear(&[0, 0]);
        assert_eq!((heard["state"].as_str(), heard["position"].is_null()), (Some("searching"), true));
        assert_eq!(heard["lines"].as_array().map(Vec::len), Some(1));
        c.jobs.finish(&p.id, Ok(()));
        ask("https://example.com/a", "it").unwrap();
        assert_eq!(c.jobs.next().map(|p| p.lines.len()), Some(2));
        c.jobs.finish(&p.id, Ok(()));
        ask("https://example.com/b", "it").unwrap();
        assert_eq!(c.jobs.next().map(|p| p.lines.len()), Some(0));
        assert_eq!(c.jobs.ids().len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }
}
