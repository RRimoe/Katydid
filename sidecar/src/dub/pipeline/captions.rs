use super::*;
use crate::dub::follow::Track;
use crate::dub::Part;

const SOUND: &str = "voice16.wav";
const VOICE: &str = "voice-part.wav";
const SOUND_RATE: usize = 16_000;
const LANGUAGE_CHECKS: usize = 5;
const MOST_PARTS: usize = 8;
const PACE_AFTER: f64 = 10.0;
const LINES_BEFORE: usize = 3;

pub fn next_part(parts: &[Part], at: f64) -> Option<usize> {
    let ahead = parts.iter().position(|p| !p.heard && p.end > at);
    ahead.or_else(|| parts.iter().position(|p| !p.heard))
}

pub fn next_line(lines: &[Line], at: f64) -> Option<usize> {
    let ahead = lines.iter().position(|l| !l.translated && l.end > at);
    ahead.or_else(|| lines.iter().position(|l| !l.translated))
}

fn line_first(line: &Line, part: &Part, at: f64) -> bool {
    match (line.end > at, part.end > at) {
        (true, false) => true,
        (false, true) => false,
        _ => line.start < part.start,
    }
}

pub fn prepared_until(p: &Project, from: f64) -> f64 {
    let part = p.parts.iter().find(|x| !x.heard && x.end > from).map(|x| x.start);
    let line = p.lines.iter().find(|l| !l.translated && l.end > from).map(|l| l.start);
    [part, line].into_iter().flatten().fold(p.seconds, f64::min).max(from.min(p.seconds))
}

fn seconds_done(p: &Project) -> f64 {
    p.parts
        .iter()
        .filter(|x| x.heard)
        .map(|x| {
            let waiting = p.lines.iter().find(|l| !l.translated && l.start < x.end && l.end > x.start);
            waiting.map_or(x.end, |l| l.start.clamp(x.start, x.end)) - x.start
        })
        .sum()
}

pub fn caption_from(reply: &str, original: &str, target: &str, source: &str) -> Option<String> {
    let text = scripts::joined(reply.lines().map(plan::clean_option).filter(|l| !l.is_empty()).collect::<Vec<_>>().iter().map(String::as_str));
    let head = target.split('-').next().unwrap_or(target);
    let short = text.chars().count() <= original.chars().count() * if scripts::latin(original) { 3 } else { 6 } + 40;
    let written = scripts::timed(head) || scripts::latin(&text);
    (text.chars().any(char::is_alphanumeric) && short && written && plan::could_be(&text, head, source)).then_some(text)
}

impl Pipeline {
    pub fn caption(mut self) -> Step<()> {
        self.show("setup", 0.0);
        self.profile_models()?;
        let needed = tools::for_captions(self.p.is_link, &self.hw);
        if !needed.iter().any(|f| f.role == "ffmpeg") {
            return Err(Failure::new("unsupported_system", format!("{} {}", self.hw.os, self.hw.arch)));
        }
        self.install(needed, missing_listener(&self.state))?;
        self.sound()?;
        self.show("listen", 0.0);
        let mut voice = WavReader::open(&self.dir.join(SOUND))?;
        self.p.seconds = voice.seconds();
        let path = self.dir.join(SOUND);
        let track = Track::new(voice.frames as usize, self.threads(), &|from, count| {
            WavReader::open(&path)
                .and_then(|mut w| w.read_mono(from as f64 / SOUND_RATE as f64, count as f64 / SOUND_RATE as f64))
                .unwrap_or_default()
        });
        self.state.captions.follow(&self.p.id, track);
        let levels = Self::levels(&mut voice)?;
        if self.p.parts.is_empty() {
            self.p.parts = audio::quiet_cuts(&levels, LEVEL_STEP, LISTEN_SECONDS)
                .into_iter()
                .map(|(start, end)| Part { start, end, heard: !Self::audible(&levels, start, end) })
                .collect();
            self.save()?;
        }
        let spoken: Vec<(f64, f64)> = self.p.parts.iter().filter(|p| Self::audible(&levels, p.start, p.end)).map(|p| (p.start, p.end)).collect();
        self.recognize_language(&mut voice, &levels, &spoken, LANGUAGE_CHECKS)?;
        let timed = scripts::timed(&self.p.spoken);
        if scripts::wide(&self.p.spoken) && !timed {
            return Err(Failure::new("language_unsupported", self.p.spoken.clone()));
        }
        if timed {
            let times = tools::listeners(true).into_iter().filter(|f| f.role == "listen-times").collect();
            self.install(times, None)?;
        }
        self.prepare(timed)
    }

    fn sound(&mut self) -> Step<()> {
        if self.dir.join(SOUND).is_file() {
            return Ok(());
        }
        let media = if self.p.is_link { self.fetch_link()? } else { PathBuf::from(&self.p.source) };
        self.show("extract", 10.0);
        let mut cmd = Command::new(self.tool("ffmpeg")?);
        cmd.current_dir(&self.dir)
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(&media)
            .args(["-map", "0:a:0", "-vn", "-af", "aresample=async=1:min_hard_comp=0.02:first_pts=0", "-ac", "1", "-ar", "16000"])
            .args(["-c:a", "pcm_s16le", "-f", "wav", "part.wav"]);
        let r = self.exec(cmd, |_| {})?;
        if !r.ok {
            return Err(Failure::new(media_problem(&r.errors), r.errors));
        }
        fs::rename(self.dir.join("part.wav"), self.dir.join(SOUND)).map_err(|e| Failure::from(e.to_string()))?;
        if media.starts_with(&self.dir) {
            let _ = fs::remove_file(media);
        }
        Ok(())
    }

    fn prepare(&mut self, timed: bool) -> Step<()> {
        let head = self.p.target.split('-').next().unwrap_or_default().to_string();
        for l in self.p.lines.iter_mut().filter(|l| l.translation.is_empty()) {
            l.translated = self.p.language == head;
        }
        let begun = Instant::now();
        let mut loading = None;
        let already = seconds_done(&self.p);
        let mut batch = 1;
        loop {
            self.check()?;
            let at = self.state.captions.playhead();
            let (line, part) = (next_line(&self.p.lines, at), next_part(&self.p.parts, at));
            match (line, part) {
                (Some(l), p) if p.is_none_or(|p| line_first(&self.p.lines[l], &self.p.parts[p], at)) => {
                    let asked = Instant::now();
                    self.caption_line(l)?;
                    loading.get_or_insert(asked.elapsed());
                }
                (_, Some(p)) => {
                    self.hear_parts(timed, p, batch)?;
                    batch = (batch * 2).min(MOST_PARTS);
                }
                _ => break,
            }
            let done = seconds_done(&self.p);
            let elapsed = (begun.elapsed() - loading.unwrap_or_default()).as_secs_f64();
            if elapsed >= PACE_AFTER {
                self.state.captions.paced((done - already) / elapsed);
            }
            self.show(if part.is_some() { "listen" } else { "translate" }, 100.0 * done / self.p.seconds.max(1.0));
            self.save()?;
        }
        if self.p.lines.is_empty() {
            return Err(Failure::new("no_speech", "no words were recognized"));
        }
        Ok(())
    }

    fn voice_only(&self, start: f64, seconds: f64) -> Step<()> {
        let convert = |from: &str, to: &str, cut: &[String], channels: &str, rate: &str| {
            let mut cmd = Command::new(self.tool("ffmpeg")?);
            cmd.current_dir(&self.dir)
                .args(["-nostdin", "-loglevel", "error", "-y"])
                .args(cut)
                .args(["-i", from, "-ac", channels, "-ar", rate, "-c:a", "pcm_s16le", to]);
            let r = self.exec(cmd, |_| {})?;
            if r.ok { Ok(()) } else { Err(Failure::new("internal", r.errors)) }
        };
        let cut = ["-ss".to_string(), format!("{start:.3}"), "-t".to_string(), format!("{seconds:.3}")];
        convert(SOUND, "part.wav", &cut, "2", "44100")?;
        let r = self.exec(self.separation(false)?, |_| {})?;
        if !r.ok {
            return Err(Failure::new("separation_failed", r.errors));
        }
        convert("part-vocals.wav", VOICE, &[], "1", "16000")
    }

    fn hear_parts(&mut self, timed: bool, first: usize, batch: usize) -> Step<()> {
        let chosen: Vec<usize> = (first..self.p.parts.len()).take_while(|&i| !self.p.parts[i].heard).take(batch).collect();
        let from = self.p.parts[first].start;
        let until = chosen.last().map_or(from, |&i| self.p.parts[i].end);
        self.voice_only(from, until - from)?;
        let levels = Self::levels(&mut WavReader::open(&self.dir.join(VOICE))?)?;
        let sound = Sound::new(&levels, LEVEL_STEP);
        let passages = chosen.iter().map(|&i| &self.p.parts[i]).map(|p| (VOICE.to_string(), p.start - from, p.end - p.start)).collect();
        let percent = self.p.percent;
        let results = self.transcribe(timed, passages, |_| percent)?;
        let mut words = Vec::new();
        for (result, &i) in results.iter().zip(&chosen) {
            words.extend(plan::words_from_asr(result, self.p.parts[i].start - from));
            self.p.parts[i].heard = true;
        }
        let mut lines = plan::build_lines(&words, &sound);
        sound.settle(&mut lines);
        let mut lines = plan::merge_short(sound.gather(lines));
        lines.retain(|l| !scripts::wordless(&l.text));
        for l in &mut lines {
            (l.start, l.end) = (l.start + from, l.end + from);
        }
        self.p.lines.extend(lines);
        self.p.lines.sort_by(|a, b| a.start.total_cmp(&b.start));
        if self.p.language.is_empty() {
            let text: Vec<&str> = self.p.lines.iter().map(|l| l.text.as_str()).collect();
            let heard = || plan::detect_language(&text.join(" ")).map(str::to_string);
            self.p.language = Some(self.p.spoken.clone()).filter(|s| !s.is_empty()).or_else(heard).unwrap_or_default();
        }
        Ok(())
    }

    fn caption_line(&mut self, index: usize) -> Step<()> {
        let head = self.p.target.split('-').next().unwrap_or_default().to_string();
        let translation = if self.p.language == head {
            String::new()
        } else {
            let mut found = None;
            for (temperature, context) in [(0.1, true), (0.4, true), (0.4, false)] {
                let line = &self.p.lines[index];
                let (system, user) = self.caption_prompt(index, context);
                let reply = self.ask(&system, &user, 60 + line.text.chars().count(), temperature)?;
                found = caption_from(&reply, &line.text, &self.p.target, &self.p.language);
                if found.is_some() {
                    break;
                }
            }
            found.unwrap_or_default()
        };
        let line = &mut self.p.lines[index];
        line.translation = translation;
        line.translated = true;
        Ok(())
    }

    fn caption_prompt(&self, index: usize, context: bool) -> (String, String) {
        let target = plan::language_name(&self.p.target);
        let system = format!(
            "You write the {target} subtitles of a video. Translate the meaning the way a native speaker would say it, short and easy to read. \
             Keep names, register and emotion. Say only what the line says: never add words, notes, quotes or speaker names. \
             Reply ONLY with the {target} text of the line to translate."
        );
        let lines = &self.p.lines;
        let mut user = String::new();
        let before = &lines[if context { index.saturating_sub(LINES_BEFORE) } else { index }..index];
        if !before.is_empty() {
            user.push_str("Lines before, only for context:\n");
            for l in before {
                user.push_str(&format!("{} => {}\n", l.text, l.translation));
            }
            user.push('\n');
        }
        if let Some(next) = lines.get(index + 1).filter(|_| context) {
            user.push_str(&format!("Line after, only for context: {}\n\n", next.text));
        }
        user.push_str(&format!("Line to translate into {target}: {}\n\nWrite in {target} only.", lines[index].text));
        (system, user)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(start: f64, heard: bool) -> Part {
        Part { start, end: start + 20.0, heard }
    }

    fn line(start: f64, translated: bool) -> Line {
        Line { start, end: start + 2.0, translated, ..Default::default() }
    }

    #[test]
    fn work_starts_from_the_point_being_watched() {
        let parts = [part(0.0, true), part(20.0, false), part(40.0, false), part(60.0, false)];
        assert_eq!((next_part(&parts, 0.0), next_part(&parts, 45.0), next_part(&parts, 90.0)), (Some(1), Some(2), Some(1)));
        let lines = [line(1.0, true), line(5.0, false), line(50.0, false)];
        assert_eq!((next_line(&lines, 0.0), next_line(&lines, 45.0), next_line(&lines, 99.0)), (Some(1), Some(2), Some(1)));
        assert!(line_first(&lines[1], &parts[1], 0.0) && !line_first(&lines[1], &parts[2], 45.0));
        assert!(line_first(&lines[2], &parts[3], 45.0) && line_first(&lines[2], &parts[1], 45.0));
    }

    #[test]
    fn only_the_reply_text_becomes_a_subtitle() {
        let it = |reply: &str| caption_from(reply, "This blade has a dark past.", "it", "en");
        assert_eq!(it("\"Questa lama ha\nun passato oscuro.\"\n").as_deref(), Some("Questa lama ha un passato oscuro."));
        assert_eq!(it("This blade has a dark past and you know it"), None);
        assert_eq!((it(""), it("...")), (None, None));
        assert_eq!(it(&"molto ".repeat(60)), None);
        assert_eq!(caption_from("この剣には暗い過去がある。", "This blade has a dark past.", "ja", "en").as_deref(), Some("この剣には暗い過去がある。"));
        assert_eq!(caption_from("这把剑有黑暗的过去。", "This blade has a dark past.", "zh-CN", "en").as_deref(), Some("这把剑有黑暗的过去。"));
    }
}
