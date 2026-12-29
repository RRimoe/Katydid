use super::scripts;
use super::plan::{ends_sentence, tempo_for, Line, Word, SENTENCE_GAP};

const REACH: f64 = 0.45;
const BREATH: f64 = 0.24;
const BLIP: f64 = 0.08;
const COMMA: f64 = 0.1;
const WORD_REACH: f64 = 0.12;
const WORD_DIP: f32 = 20.0;
const SPLICE: f64 = 0.15;
const LONGEST_PAUSE: f64 = 0.35;
const LONGEST_SPILL: f64 = 0.6;
const TURN_GAP: f64 = 0.32;
const TURN_SLACK: f64 = 0.15;
const GHOST: f64 = 0.16;
const GHOST_REACH: f64 = 1.5;
const LONGEST_TURN: f64 = 8.0;
const SHORTEST_TURN: f64 = 0.3;
const AROUND: f64 = 1.5;
const BELOW_PEAK: f32 = 28.0;
const SILENCE: f32 = -62.0;
const DRIFT_COST: f32 = 30.0;
const MOST_PHRASES: usize = 8;
const MOST_CUTS: usize = 12;

pub type Span = (f64, f64);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Piece {
    pub from: f64,
    pub to: f64,
    pub at: f64,
    pub tempo: f64,
}

pub struct Sound {
    step: f64,
    levels: Vec<f32>,
    active: Vec<bool>,
}

impl Sound {
    pub fn new(rms: &[f32], step: f64) -> Self {
        let levels: Vec<f32> = rms.iter().map(|l| 20.0 * l.max(1e-6).log10()).collect();
        let around = (AROUND / step) as usize;
        let active = (0..levels.len())
            .map(|i| {
                let near = &levels[i.saturating_sub(around)..(i + around + 1).min(levels.len())];
                let peak = near.iter().copied().fold(f32::MIN, f32::max);
                levels[i] > (peak - BELOW_PEAK).max(SILENCE)
            })
            .collect();
        Self { step, levels, active }
    }

    pub fn of(samples: &[f32], rate: u32) -> Self {
        let frame = (rate as usize / 50).max(1);
        let rms: Vec<f32> = samples.chunks(frame).map(super::audio::rms).collect();
        Self::new(&rms, frame as f64 / rate as f64)
    }

    fn frame(&self, at: f64) -> usize {
        ((at.max(0.0) / self.step + 1e-6) as usize).min(self.levels.len())
    }

    fn quietest(&self, from: f64, to: f64, low: f64, high: f64) -> f64 {
        let (a, b) = (self.frame(low), self.frame(high));
        let cost = |i: usize| {
            let near = &self.levels[i.saturating_sub(1)..(i + 2).min(self.levels.len())];
            let level = near.iter().sum::<f32>() / near.len() as f32;
            let at = i as f64 * self.step;
            level + DRIFT_COST * ((from - at).max(at - to).max(0.0)) as f32
        };
        (a..b).min_by(|&x, &y| cost(x).total_cmp(&cost(y))).map_or((from + to) / 2.0, |i| (i as f64 + 0.5) * self.step)
    }

    pub fn phrases(&self, start: f64, end: f64) -> Vec<Span> {
        self.runs(start, end, BREATH)
    }

    pub fn spoken(&self, start: f64, end: f64, words: &[f64]) -> Vec<Span> {
        let mut out = self.runs(start, end, COMMA);
        let peak = self.levels[self.frame(start)..self.frame(end)].iter().copied().fold(f32::MIN, f32::max);
        for &word in words {
            let Some(i) = out.iter().position(|p| word - p.0 > SHORTEST_TURN && p.1 - word > SHORTEST_TURN) else { continue };
            let (a, b) = (self.frame(word - WORD_REACH), self.frame(word + WORD_REACH));
            let quiet = |f: usize| self.levels[f] < peak - WORD_DIP;
            let Some(low) = (a..b).min_by(|&x, &y| self.levels[x].total_cmp(&self.levels[y])).filter(|&f| quiet(f)) else { continue };
            let (mut from, mut to) = (low, low + 1);
            while from > a && quiet(from - 1) {
                from -= 1;
            }
            while to < b && quiet(to) {
                to += 1;
            }
            if to - from >= 2 {
                let last = out[i].1;
                out[i].1 = from as f64 * self.step;
                out.insert(i + 1, (to as f64 * self.step, last));
            }
        }
        out
    }

    pub fn spill(&self, line: Span, low: f64, high: f64) -> Span {
        let (first, last) = (self.frame(low), self.frame(high));
        let near = (BREATH / self.step) as usize;
        let most = (LONGEST_SPILL / self.step) as usize;
        let (start, end) = (self.frame(line.0).clamp(first, last), self.frame(line.1).clamp(first, last));
        let mut from = start;
        while let Some(f) = (from.saturating_sub(near).max(first)..from).find(|&f| self.active[f]) {
            from = f;
        }
        let mut to = end;
        while let Some(f) = (to..(to + near).min(last)).rev().find(|&f| self.active[f]) {
            to = f + 1;
        }
        let from = if start - from <= most { from as f64 * self.step } else { line.0 };
        let to = if to - end <= most { to as f64 * self.step } else { line.1 };
        (from.min(line.0), to.max(line.1))
    }

    fn runs(&self, start: f64, end: f64, breath: f64) -> Vec<Span> {
        let (a, b) = (self.frame(start), self.frame(end));
        let mut out: Vec<Span> = Vec::new();
        let mut i = a;
        while i < b {
            if !self.active[i] {
                i += 1;
                continue;
            }
            let from = i;
            while i < b && self.active[i] {
                i += 1;
            }
            let run = (from as f64 * self.step, i as f64 * self.step);
            match out.last_mut() {
                Some(last) if run.0 - last.1 < breath => last.1 = run.1,
                _ => out.push(run),
            }
        }
        out.retain(|p| p.1 - p.0 >= BLIP);
        out
    }

    fn pauses(&self) -> Vec<Span> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.active.len() {
            let from = i;
            while i < self.active.len() && !self.active[i] {
                i += 1;
            }
            if (i - from) as f64 * self.step >= TURN_GAP {
                out.push((from as f64 * self.step, i as f64 * self.step));
            }
            i = i.max(from + 1);
        }
        out
    }

    pub fn breaks(&self, words: &[Word]) -> Vec<bool> {
        let mut out = vec![false; words.len()];
        let mut near = 0;
        for (from, to) in self.pauses() {
            let middle = (from + to) / 2.0;
            let between = |i: usize| (words[i].end + words[i + 1].start) / 2.0;
            while near + 2 < words.len() && (between(near + 1) - middle).abs() <= (between(near) - middle).abs() {
                near += 1;
            }
            let Some([before, after]) = words.get(near..near + 2) else {
                continue;
            };
            if before.start > from + TURN_SLACK || after.end < to - TURN_SLACK || after.start < from - TURN_SLACK {
                continue;
            }
            let next = after.text.trim_start_matches(|c: char| !c.is_alphabetic());
            let own = next == "I" || next.starts_with("I'") || next.starts_with("I’");
            let turn = next.chars().next().is_some_and(char::is_uppercase) && !own;
            out[near] |= to - from >= SENTENCE_GAP || turn;
        }
        out
    }

    pub fn gather(&self, lines: Vec<Line>) -> Vec<Line> {
        let mut out: Vec<Line> = Vec::new();
        for line in lines {
            let voiced: f64 = self.phrases(line.start, line.end).iter().map(|p| p.1 - p.0).sum();
            match out.last_mut() {
                Some(prev) if voiced < GHOST && line.start - prev.end < GHOST_REACH && !ends_sentence(&prev.text) => {
                    prev.text = scripts::joined([prev.text.as_str(), &line.text]);
                }
                _ => out.push(line),
            }
        }
        out
    }

    pub fn turns(&self) -> Vec<Line> {
        let mut out: Vec<Line> = Vec::new();
        for (start, end) in self.phrases(0.0, self.levels.len() as f64 * self.step) {
            match out.last_mut() {
                Some(prev) if start - prev.end < TURN_GAP && end - prev.start <= LONGEST_TURN => prev.end = end,
                _ => out.push(Line { start, end, ..Default::default() }),
            }
        }
        out.retain(|l| l.end - l.start >= SHORTEST_TURN);
        out
    }

    pub fn settle(&self, lines: &mut [Line]) {
        let heard: Vec<Span> = lines.iter().map(|l| (l.start, l.end)).collect();
        let edges: Vec<Option<f64>> = heard
            .windows(2)
            .map(|p| {
                let (prev, next) = (p[0], p[1]);
                (next.0 - prev.1 < REACH * 2.0).then(|| {
                    let (from, to) = (prev.1.min(next.0), prev.1.max(next.0));
                    self.quietest(from, to, (from - REACH).max(prev.0 + 0.15), (to + REACH).min(next.1 - 0.15))
                })
            })
            .collect();
        for (i, line) in lines.iter_mut().enumerate() {
            let low = i.checked_sub(1).and_then(|p| edges[p]).unwrap_or_else(|| {
                let before = i.checked_sub(1).map_or(0.0, |p| heard[p].1);
                (heard[i].0 - REACH).max(before.min(heard[i].0))
            });
            let high = edges.get(i).copied().flatten().unwrap_or_else(|| {
                let after = heard.get(i + 1).map_or(f64::MAX, |n| n.0);
                (heard[i].1 + REACH).min(after.max(heard[i].1))
            });
            let (low, high) = (self.frame(low), self.frame(high));
            if high <= low + 2 {
                continue;
            }
            let on = |f: usize| self.active[f];
            let mut start = self.frame(heard[i].0).clamp(low, high - 1);
            if on(start) {
                while start > low && (on(start - 1) || (start >= low + 2 && on(start - 2))) {
                    start -= 1;
                }
            } else if let Some(f) = (start..high - 1).find(|&f| on(f) && on(f + 1)) {
                start = f;
            }
            let mut end = self.frame(heard[i].1).clamp(low + 1, high);
            if on(end - 1) {
                while end < high && (on(end) || (end + 1 < high && on(end + 1))) {
                    end += 1;
                }
            } else if let Some(f) = (low + 1..end).rev().find(|&f| on(f) && on(f - 1)) {
                end = f + 1;
            }
            if end > start + 4 {
                line.start = start as f64 * self.step;
                line.end = end as f64 * self.step;
            }
        }
    }
}

fn length(spans: &[Span]) -> f64 {
    match (spans.first(), spans.last()) {
        (Some(a), Some(b)) => (b.1 - a.0).max(0.05),
        _ => 0.05,
    }
}

fn inner_pauses(spans: &[Span]) -> f64 {
    spans.windows(2).map(|w| w[1].0 - w[0].1).sum()
}

fn splice(gap: f64) -> f64 {
    if gap < COMMA { SPLICE } else { 0.0 }
}

fn cost(original: &[Span], dubbed: &[Span], last: bool, room: f64) -> f64 {
    let slot = length(original);
    let seconds = length(dubbed);
    let stretch = (seconds / (slot + if last { room } else { 0.0 })).ln();
    let bend = if stretch > 0.0 { stretch * 1.5 } else { -stretch };
    slot * bend * bend * 2.0 + inner_pauses(original) * 0.4
}

fn squeeze(mut spans: Vec<Span>, most: usize) -> Vec<Span> {
    while spans.len() > most {
        let gap = |i: usize| spans[i + 1].0 - spans[i].1;
        let i = (0..spans.len() - 1).min_by(|&a, &b| gap(a).total_cmp(&gap(b))).unwrap_or(0);
        spans[i].1 = spans[i + 1].1;
        spans.remove(i + 1);
    }
    spans
}

fn pairing(original: &[Span], dubbed: &[Span], room: f64) -> (f64, Vec<(usize, usize)>) {
    let mut best = (cost(original, dubbed, true, room), vec![(original.len(), dubbed.len())]);
    for i in 1..original.len() {
        for j in 1..dubbed.len() {
            let head = cost(&original[..i], &dubbed[..j], false, 0.0) + splice(dubbed[j].0 - dubbed[j - 1].1);
            if head >= best.0 {
                continue;
            }
            let (tail, groups) = pairing(&original[i..], &dubbed[j..], room);
            if head + tail < best.0 {
                best = (head + tail, std::iter::once((i, j)).chain(groups).collect());
            }
        }
    }
    best
}

pub fn align(original: &[Span], dubbed: &[Span], room: f64) -> Vec<Piece> {
    if original.is_empty() || dubbed.is_empty() {
        return Vec::new();
    }
    let (original, dubbed) = (squeeze(original.to_vec(), MOST_PHRASES), squeeze(dubbed.to_vec(), MOST_CUTS));
    let (_, groups) = pairing(&original, &dubbed, room);
    let (mut o, mut d) = (0, 0);
    let mut free = f64::MIN;
    let mut out = Vec::new();
    for (n, (i, j)) in groups.iter().enumerate() {
        let (theirs, ours) = (&original[o..o + i], &dubbed[d..d + j]);
        let spare = original.get(o + i).map_or(room, |next| (next.0 - theirs[i - 1].1 - 0.08).max(0.0));
        let seconds = length(ours);
        let tempo = tempo_for(seconds, length(theirs), spare);
        let at = if n == 0 { theirs[0].0 } else { theirs[0].0.max(free) };
        free = at + seconds / tempo + 0.06;
        let pauses = ours.windows(2).filter(|w| splice(w[1].0 - w[0].1) == 0.0).count();
        let spread = ((theirs[i - 1].1 - at - seconds / tempo) / pauses.max(1) as f64).clamp(0.0, LONGEST_PAUSE);
        let (mut from, mut start) = (ours[0].0, at);
        for w in ours.windows(2).filter(|w| spread > 0.05 && splice(w[1].0 - w[0].1) == 0.0) {
            out.push(Piece { from, to: w[0].1, at: start, tempo });
            start += (w[1].0 - from) / tempo + spread;
            free += spread;
            from = w[1].0;
        }
        out.push(Piece { from, to: ours[j - 1].1, at: start, tempo });
        o += i;
        d += j;
    }
    out
}

pub fn drift(pieces: &[Piece], original: &[Span]) -> f64 {
    let end = pieces.last().map_or(0.0, |p| p.at + (p.to - p.from) / p.tempo);
    let want = original.last().map_or(0.0, |o| o.1);
    let bend: f64 = pieces.iter().map(|p| (p.tempo.ln().abs() - 0.05).max(0.0)).sum::<f64>() / pieces.len().max(1) as f64;
    let slot = length(original);
    let late = (end - want) / slot;
    bend + if late > 0.0 { late * 1.4 } else { -late * 0.6 }
}

#[cfg(test)]
mod tests {
    use super::super::plan::MIN_TEMPO;
    use super::*;

    fn sound(parts: &[(f64, f32)]) -> Sound {
        let rms: Vec<f32> = parts.iter().flat_map(|&(s, l)| std::iter::repeat_n(l, (s / 0.02).round() as usize)).collect();
        Sound::new(&rms, 0.02)
    }

    fn line(start: f64, end: f64) -> Line {
        Line { start, end, ..Default::default() }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.045
    }

    #[test]
    fn lines_move_to_where_the_voice_is() {
        let s = sound(&[(1.2, 0.0), (1.4, 0.1), (0.4, 0.0), (2.0, 0.1), (0.06, 0.005), (1.0, 0.1), (1.0, 0.0)]);
        let mut lines = [line(0.9, 2.8), line(2.8, 5.2), line(5.2, 6.5)];
        s.settle(&mut lines);
        let got: Vec<Span> = lines.iter().map(|l| (l.start, l.end)).collect();
        for (g, want) in got.iter().zip([(1.2, 2.6), (3.0, 5.0), (5.06, 6.06)]) {
            assert!(close(g.0, want.0) && close(g.1, want.1), "{got:?}");
        }
    }

    #[test]
    fn a_short_dub_follows_the_pauses_of_the_original() {
        let original = [(0.0, 3.2), (3.8, 6.0)];
        let one_comma = align(&original, &[(0.0, 2.6), (2.75, 4.4)], 0.0);
        assert_eq!(one_comma.len(), 2);
        assert!(close(one_comma[1].at, 3.8), "{one_comma:?}");
        let spread = align(&[(0.0, 4.0)], &[(0.0, 1.4), (1.6, 2.8)], 0.0);
        assert_eq!(spread.len(), 2);
        assert!(close(spread[1].at, 1.6 / MIN_TEMPO + LONGEST_PAUSE), "{spread:?}");
    }

    #[test]
    fn words_give_places_to_cut_only_where_the_voice_drops() {
        let s = sound(&[(1.0, 0.1), (0.06, 0.002), (1.0, 0.1), (0.06, 0.002), (1.0, 0.1)]);
        let cut = s.spoken(0.0, 3.12, &[0.0, 0.5, 1.05]);
        assert_eq!(cut.len(), 2, "{cut:?}");
        assert!(close(cut[1].0, 1.06), "{cut:?}");
        assert_eq!(s.spoken(0.0, 3.12, &[]).len(), 1);
    }

    #[test]
    fn a_word_left_outside_the_line_is_silenced_but_a_laugh_is_not() {
        let s = sound(&[(1.0, 0.0), (0.3, 0.05), (2.0, 0.1), (0.1, 0.0), (0.2, 0.05), (2.0, 0.0)]);
        let (from, to) = s.spill((1.3, 3.3), 0.0, 5.6);
        assert!(close(from, 1.0) && close(to, 3.6), "{from} {to}");
        assert!(close(s.spill((1.3, 3.3), 1.2, 3.35).1, 3.3));
        let laugh = sound(&[(2.0, 0.1), (0.1, 0.0), (2.0, 0.1), (1.0, 0.0)]);
        assert!(close(laugh.spill((0.0, 2.0), 0.0, 5.1).1, 2.0));
    }

    #[test]
    fn silent_lines_stay_where_they_were() {
        let s = sound(&[(3.0, 0.0)]);
        let mut lines = [line(1.0, 2.0)];
        s.settle(&mut lines);
        assert_eq!((lines[0].start, lines[0].end), (1.0, 2.0));
        assert!(s.phrases(1.0, 2.0).is_empty());
    }

    #[test]
    fn a_word_heard_in_silence_joins_the_line_before() {
        let s = sound(&[(0.2, 0.0), (1.0, 0.1), (0.9, 0.0), (0.08, 0.1), (1.0, 0.0)]);
        let said = |start, end, text: &str| Line { text: text.into(), ..line(start, end) };
        let mut lines = vec![said(0.1, 0.9, "This is pretty"), said(1.9, 2.3, "freaky.")];
        s.settle(&mut lines);
        assert!(lines[0].end <= lines[1].start);
        let lines = s.gather(lines);
        assert_eq!((lines.len(), lines[0].text.as_str()), (1, "This is pretty freaky."));
        assert_eq!(s.gather(vec![said(0.1, 0.9, "No."), said(1.9, 2.3, "Go.")]).len(), 2);
    }

    #[test]
    fn turns_follow_the_pauses() {
        let s = sound(&[(0.5, 0.0), (1.0, 0.1), (0.28, 0.0), (1.0, 0.1), (0.6, 0.0), (0.2, 0.1), (0.6, 0.0), (1.0, 0.1), (0.5, 0.0)]);
        let got: Vec<Span> = s.turns().iter().map(|l| (l.start, l.end)).collect();
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(close(got[0].0, 0.5) && close(got[0].1, 2.78) && close(got[1].0, 4.18), "{got:?}");
    }

    #[test]
    fn a_pause_before_a_capital_letter_is_another_line() {
        let s = sound(&[(1.0, 0.1), (0.44, 0.0), (1.0, 0.1), (0.44, 0.0), (1.0, 0.1)]);
        let w = |start, end, text: &str| Word { start, end, text: text.into() };
        let words = [w(0.0, 0.4, "of"), w(0.4, 1.1, "Phantom"), w(1.4, 1.8, "We're"), w(1.8, 2.4, "done"), w(2.8, 3.3, "I'm"), w(3.3, 3.8, "here")];
        assert_eq!(s.breaks(&words), [false, true, false, false, false, false]);
        assert_eq!(s.breaks(&words[..1]), [false]);
        let late = sound(&[(1.2, 0.0), (0.9, 0.1), (3.0, 0.0)]);
        assert_eq!(late.breaks(&[w(0.88, 1.1, "You're"), w(1.1, 1.5, "a"), w(1.5, 1.9, "jerk")]), [false, false, false]);
        let inside = sound(&[(1.0, 0.0), (1.2, 0.1), (0.9, 0.0), (0.1, 0.1), (1.0, 0.0)]);
        assert_eq!(inside.breaks(&[w(1.0, 1.4, "This"), w(1.4, 1.8, "pretty"), w(1.85, 3.1, "freaky.")]), [false, false, false]);
        assert!(s.breaks(&[]).is_empty());
    }

    #[test]
    fn phrases_are_split_at_real_pauses() {
        let s = sound(&[(0.5, 0.1), (0.1, 0.0), (0.5, 0.1), (0.4, 0.0), (1.0, 0.1), (0.4, 0.0), (0.04, 0.1), (0.5, 0.0)]);
        let p = s.phrases(0.0, 3.5);
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(close(p[0].1, 1.1) && close(p[1].0, 1.5) && close(p[1].1, 2.5));
    }

    #[test]
    fn each_phrase_starts_with_the_original_one() {
        let original = [(10.0, 11.0), (12.0, 14.0)];
        let pieces = align(&original, &[(0.0, 1.05), (1.3, 3.3)], 0.0);
        assert_eq!(pieces.len(), 2);
        assert_eq!((pieces[0].at, pieces[1].at), (10.0, 12.0));
        assert!((pieces[1].tempo - 1.0).abs() < 1e-9);
        let whole = align(&original, &[(0.0, 3.9)], 0.0);
        assert_eq!((whole.len(), whole[0].at), (1, 10.0));
        assert!(align(&original, &[], 0.0).is_empty());
    }

    #[test]
    fn unlike_pauses_are_grouped_by_length() {
        let pieces = align(&[(0.0, 1.0), (1.6, 4.6)], &[(0.0, 1.0), (1.3, 2.7), (3.0, 4.3)], 0.0);
        assert_eq!(pieces.len(), 2);
        assert_eq!((pieces[1].from, pieces[1].to, pieces[1].at), (1.3, 4.3, 1.6));
        let many: Vec<Span> = (0..40).map(|i| (i as f64, i as f64 + 0.7)).collect();
        assert!(align(&many, &many, 0.0).len() <= MOST_PHRASES);
    }

    #[test]
    fn a_late_phrase_never_covers_the_one_before() {
        let pieces = align(&[(0.0, 1.0), (1.3, 2.3)], &[(0.0, 2.2), (2.6, 3.0)], 0.0);
        for p in pieces.windows(2) {
            assert!(p[1].at >= p[0].at + (p[0].to - p[0].from) / p[0].tempo);
        }
    }

    #[test]
    fn drift_prefers_the_take_that_lands_on_time() {
        let original = [(0.0, 2.0)];
        let of = |seconds: f64| drift(&align(&original, &[(0.0, seconds)], 0.0), &original);
        assert!(of(2.0) < 0.01);
        assert!(of(2.0) < of(2.4) && of(2.4) < of(4.0) && of(2.0) < of(1.2));
    }
}
