use std::f32::consts::PI;
use std::thread;

pub const RATE: usize = 16_000;
const LOW: usize = 8_000;
const FRAME: usize = 2048;
const HOP: usize = 128;
const BLOCK: usize = 4800;
const BANDS: usize = 33;
const BAND_FROM: f32 = 300.0;
const BAND_TO: f32 = 2000.0;
const KEEP: usize = LOW * 9;
const STEP: usize = LOW * 2 / 5;
const SEARCH_STEP: usize = LOW / 2;
const NEAR_WINDOW: usize = LOW * 3 / 2;
const NEAR_REACH: f64 = 0.6;
const NEAR_LIMIT: f64 = 0.38;
const FAR_LIMIT: f64 = 0.33;
const FAR_SHORTEST: usize = LOW * 2;
const FAR_WINDOW: usize = LOW * 3;
const TWIN_MARGIN: f64 = 0.04;
const TWIN_APART: f64 = 0.4;
const COARSE: usize = 4;
const KEPT_COARSE: usize = 24;
const LOUD: f32 = 0.0015;
const SILENT: f32 = 0.0002;
const SILENT_FOR: usize = LOW / 4;
const MISSES: usize = 2;
const FORGIVEN: usize = 6;
const SPEEDS: [f64; 6] = [1.0, 1.25, 1.5, 2.0, 1.75, 0.75];

struct Fourier {
    window: Vec<f32>,
    turns: Vec<(f32, f32)>,
    order: Vec<usize>,
    edges: Vec<usize>,
}

impl Fourier {
    fn new() -> Self {
        let bits = FRAME.trailing_zeros();
        let edge = |b: usize| {
            let hz = BAND_FROM * (BAND_TO / BAND_FROM).powf(b as f32 / BANDS as f32);
            (hz * FRAME as f32 / LOW as f32).round() as usize
        };
        Self {
            window: (0..FRAME).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / FRAME as f32).cos()).collect(),
            turns: (0..FRAME / 2).map(|i| (-2.0 * PI * i as f32 / FRAME as f32).sin_cos()).map(|(s, c)| (c, s)).collect(),
            order: (0..FRAME).map(|i| i.reverse_bits() >> (usize::BITS - bits)).collect(),
            edges: (0..=BANDS).map(edge).collect(),
        }
    }

    fn bands(&self, samples: &[f32]) -> [f32; BANDS] {
        let mut re: Vec<f32> = self.order.iter().map(|&i| samples[i] * self.window[i]).collect();
        let mut im = vec![0.0f32; FRAME];
        let mut half = 1;
        while half < FRAME {
            let stride = FRAME / (half * 2);
            for block in (0..FRAME).step_by(half * 2) {
                for k in 0..half {
                    let (c, s) = self.turns[k * stride];
                    let (a, b) = (block + k, block + k + half);
                    let (x, y) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                    (re[b], im[b]) = (re[a] - x, im[a] - y);
                    re[a] += x;
                    im[a] += y;
                }
            }
            half *= 2;
        }
        let mut out = [0.0; BANDS];
        for (b, energy) in out.iter_mut().enumerate() {
            *energy = (self.edges[b]..self.edges[b + 1]).map(|i| re[i] * re[i] + im[i] * im[i]).sum();
        }
        out
    }

    fn print(&self, samples: &[f32], hop: f64) -> Vec<u32> {
        if samples.len() < FRAME {
            return Vec::new();
        }
        let count = ((samples.len() - FRAME) as f64 / hop) as usize + 1;
        let at = |n: usize| (n as f64 * hop).round() as usize;
        let mut before = self.bands(&samples[..FRAME]);
        let mut out = Vec::with_capacity(count);
        for n in 1..count {
            let now = self.bands(&samples[at(n)..at(n) + FRAME]);
            let mut bits = 0u32;
            for b in 0..BANDS - 1 {
                let rises = (now[b] - now[b + 1]) - (before[b] - before[b + 1]) > 0.0;
                bits |= (rises as u32) << b;
            }
            out.push(bits);
            before = now;
        }
        out
    }
}

fn halve(samples: &[f32]) -> Vec<f32> {
    samples.chunks_exact(2).map(|p| (p[0] + p[1]) / 2.0).collect()
}

fn level(samples: &[f32]) -> f32 {
    super::audio::rms(samples)
}

pub struct Track {
    print: Vec<u32>,
    levels: Vec<f32>,
    pub seconds: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Match {
    frame: usize,
    wrong: f64,
}

impl Track {
    pub fn new(length: usize, threads: usize, read: &(impl Fn(usize, usize) -> Vec<f32> + Sync)) -> Self {
        let frames = (length / 2).saturating_sub(FRAME) / HOP;
        let fourier = Fourier::new();
        let blocks: Vec<usize> = (0..frames.max(1)).step_by(BLOCK).collect();
        let hear = |from: usize| {
            let to = (from + BLOCK).min(frames);
            let low = halve(&read(from * HOP * 2, (BLOCK * HOP + FRAME) * 2));
            let print = fourier.print(&low[..((to - from) * HOP + FRAME).min(low.len())], HOP as f64);
            let own = low.len().min(if to == frames { low.len() } else { BLOCK * HOP });
            (print, low[..own].chunks(LOW / 10).map(level).collect::<Vec<f32>>())
        };
        let hear = &hear;
        let parts: Vec<(Vec<u32>, Vec<f32>)> = thread::scope(|s| {
            let share = blocks.len().div_ceil(threads.max(1));
            let jobs: Vec<_> = blocks.chunks(share).map(|b| s.spawn(move || b.iter().map(|&from| hear(from)).collect::<Vec<_>>())).collect();
            jobs.into_iter().flat_map(|j| j.join().unwrap_or_default()).collect()
        });
        let (print, levels): (Vec<Vec<u32>>, Vec<Vec<f32>>) = parts.into_iter().unzip();
        Self { print: print.concat(), levels: levels.concat(), seconds: length as f64 / RATE as f64 }
    }

    fn loud(&self, at: f64) -> bool {
        self.levels.get((at.max(0.0) * 10.0) as usize).is_some_and(|&l| l > LOUD)
    }

    fn wrong(&self, query: &[u32], at: usize, every: usize) -> f64 {
        let there = &self.print[at..at + query.len()];
        let pairs = query.iter().zip(there).step_by(every);
        let bits: u32 = pairs.map(|(a, b)| (a ^ b).count_ones()).sum();
        bits as f64 / (query.len().div_ceil(every) * 32) as f64
    }

    fn best(&self, query: &[u32], from: usize, to: usize) -> Option<Match> {
        let last = (self.print.len() + 1).checked_sub(query.len()).filter(|_| !query.is_empty())?;
        (from.min(last)..to.min(last))
            .map(|frame| Match { frame, wrong: self.wrong(query, frame, 1) })
            .min_by(|a, b| a.wrong.total_cmp(&b.wrong))
    }

    fn search(&self, query: &[u32]) -> Vec<Match> {
        let Some(last) = (self.print.len() + 1).checked_sub(query.len()).filter(|_| !query.is_empty()) else {
            return Vec::new();
        };
        let mut top: Vec<Match> = Vec::new();
        for frame in 0..last {
            let wrong = self.wrong(query, frame, COARSE);
            if top.len() < KEPT_COARSE || top.last().is_some_and(|t| wrong < t.wrong) {
                let place = top.partition_point(|t| t.wrong <= wrong);
                top.insert(place, Match { frame, wrong });
                top.truncate(KEPT_COARSE);
            }
        }
        let mut found: Vec<Match> = top.iter().filter_map(|t| self.best(query, t.frame.saturating_sub(2), t.frame + 3)).collect();
        found.sort_by(|a, b| a.wrong.total_cmp(&b.wrong));
        let mut apart: Vec<Match> = Vec::new();
        for m in found {
            if apart.iter().all(|a| a.frame.abs_diff(m.frame) as f64 * HOP as f64 / LOW as f64 > TWIN_APART) {
                apart.push(m);
            }
        }
        apart
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Playing {
    Searching,
    Following,
    Paused,
}

impl Playing {
    pub fn name(self) -> &'static str {
        match self {
            Self::Searching => "searching",
            Self::Following => "following",
            Self::Paused => "paused",
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Hold {
    anchor: f64,
    at: usize,
    speed: f64,
}

pub struct Follower {
    fourier: Fourier,
    recent: Vec<f32>,
    odd: Option<f32>,
    heard: usize,
    fresh: usize,
    silent: usize,
    checked: usize,
    misses: usize,
    tries: usize,
    hold: Option<Hold>,
    last: Option<f64>,
    pub state: Playing,
}

impl Default for Follower {
    fn default() -> Self {
        Self::new()
    }
}

impl Follower {
    pub fn new() -> Self {
        Self {
            fourier: Fourier::new(),
            recent: Vec::new(),
            odd: None,
            heard: 0,
            fresh: 0,
            silent: 0,
            checked: 0,
            misses: 0,
            tries: 0,
            hold: None,
            last: None,
            state: Playing::Searching,
        }
    }

    pub fn speed(&self) -> f64 {
        self.hold.map_or(1.0, |h| h.speed)
    }

    pub fn position(&self) -> Option<f64> {
        match self.state {
            Playing::Searching => None,
            _ => self.expected(),
        }
    }

    fn expected(&self) -> Option<f64> {
        let hold = self.hold?;
        let since = if self.state == Playing::Paused { 0 } else { self.heard - hold.at };
        Some(hold.anchor + hold.speed * since as f64 / LOW as f64)
    }

    pub fn feed(&mut self, track: &Track, samples: &[f32]) {
        let joined: Vec<f32> = self.odd.take().into_iter().chain(samples.iter().copied()).collect();
        self.odd = (joined.len() % 2 == 1).then(|| joined[joined.len() - 1]);
        for part in halve(&joined).chunks(LOW / 20) {
            self.take(track, part);
        }
        if let Some(at) = self.position() {
            self.last = Some(at);
        }
    }

    fn take(&mut self, track: &Track, part: &[f32]) {
        self.recent.extend_from_slice(part);
        let extra = self.recent.len().saturating_sub(KEEP);
        self.recent.drain(..extra);
        self.heard += part.len();
        if level(part) <= SILENT {
            self.silent += part.len();
            self.quiet(track);
            return;
        }
        if self.silent >= SILENT_FOR {
            self.fresh = 0;
            self.checked = self.heard;
        }
        self.silent = 0;
        self.fresh += part.len();
        if self.state == Playing::Paused {
            if let Some(h) = self.hold.as_mut() {
                h.at = self.heard - part.len();
            }
            self.state = Playing::Following;
            self.misses = 0;
        }
        match self.state {
            Playing::Following if self.heard - self.checked >= STEP && (self.misses > 0 || self.fresh >= NEAR_WINDOW) => {
                self.checked = self.heard;
                self.check(track);
            }
            Playing::Searching if self.heard - self.checked >= SEARCH_STEP && self.fresh >= FAR_SHORTEST => {
                self.checked = self.heard;
                self.find(track);
            }
            _ => {}
        }
    }

    fn quiet(&mut self, track: &Track) {
        if self.state != Playing::Following || self.silent < SILENT_FOR {
            return;
        }
        let (Some(now), speed) = (self.expected(), self.speed()) else { return };
        let gone = self.silent as f64 / LOW as f64 * speed;
        let steps = (gone * 10.0) as usize;
        let from = (0..=steps).map(|n| now - gone + n as f64 / 10.0).find(|&t| track.loud(t) && track.loud(t + 0.1));
        if let Some(stopped) = from.filter(|&t| now - t >= SILENT_FOR as f64 / LOW as f64 * speed * 0.8) {
            self.hold = Some(Hold { anchor: stopped, at: self.heard, speed });
            self.state = Playing::Paused;
        }
    }

    fn query(&self, length: usize, speed: f64) -> (Vec<u32>, usize) {
        let samples = &self.recent[self.recent.len() - length.min(self.recent.len())..];
        (self.fourier.print(samples, HOP as f64 / speed), samples.len())
    }

    fn hold_at(&mut self, frame: usize, length: usize, speed: f64) {
        let middle = (frame * HOP + FRAME / 2) as f64 / LOW as f64;
        let after = (length - FRAME / 2) as f64 / LOW as f64;
        self.hold = Some(Hold { anchor: middle + speed * after, at: self.heard, speed });
        self.state = Playing::Following;
        self.misses = 0;
        self.tries = 0;
    }

    fn check(&mut self, track: &Track) {
        let (Some(now), speed) = (self.expected(), self.speed()) else { return };
        let (query, length) = self.query(NEAR_WINDOW, speed);
        let from = now - speed * (length - FRAME / 2) as f64 / LOW as f64;
        let frame = |at: f64| ((at * LOW as f64 - (FRAME / 2) as f64) / HOP as f64).max(0.0) as usize;
        if let Some(m) = track.best(&query, frame(from - NEAR_REACH), frame(from + NEAR_REACH) + 1).filter(|m| m.wrong < NEAR_LIMIT) {
            self.hold_at(m.frame, length, speed);
            return;
        }
        self.misses += 1;
        if self.misses == 1 {
            self.fresh = self.fresh.min(STEP * 2);
        } else if self.fresh >= FAR_SHORTEST {
            self.find(track);
        }
        if self.misses >= FORGIVEN || (self.misses >= MISSES && now > track.seconds) {
            self.state = Playing::Searching;
            self.tries = 0;
        }
    }

    fn find(&mut self, track: &Track) {
        let speed = if self.tries % 2 == 0 { self.speed() } else { SPEEDS[self.tries / 2 % SPEEDS.len()] };
        self.tries += 1;
        let longest = if self.tries > SPEEDS.len() { KEEP } else { FAR_WINDOW };
        let (query, length) = self.query(self.fresh.min(longest), speed);
        let found = track.search(&query);
        let Some(first) = found.first().filter(|m| m.wrong < FAR_LIMIT) else { return };
        let twins: Vec<&Match> = found.iter().filter(|m| m.wrong < first.wrong + TWIN_MARGIN).collect();
        if twins.len() > 1 && length < KEEP - LOW {
            return;
        }
        let was = self.last.unwrap_or(0.0);
        let near = |m: &&&Match| ((m.frame * HOP) as f64 / LOW as f64 - was).abs();
        if let Some(frame) = twins.iter().min_by(|a, b| near(a).total_cmp(&near(b))).map(|m| m.frame) {
            self.hold_at(frame, length, speed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Noise(u64);

    impl Noise {
        fn next(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 40) as f32 / (1u64 << 23) as f32 - 1.0
        }
    }

    fn song(seconds: usize, seed: u64) -> Vec<f32> {
        let mut noise = Noise(seed);
        let mut out = Vec::new();
        for _ in 0..seconds * 5 {
            let tones: Vec<(f32, f32)> = (0..5).map(|_| (1100.0 + 850.0 * noise.next(), 0.05 + 0.04 * noise.next())).collect();
            for i in 0..RATE / 5 {
                let t = i as f32 / RATE as f32;
                out.push(tones.iter().map(|(hz, a)| a * (2.0 * PI * hz * t).sin()).sum::<f32>());
            }
        }
        out
    }

    fn track(film: &[f32], threads: usize) -> Track {
        Track::new(film.len(), threads, &|from, count| film[from.min(film.len())..(from + count).min(film.len())].to_vec())
    }

    fn play(f: &mut Follower, track: &Track, samples: &[f32]) {
        for part in samples.chunks(RATE / 4) {
            f.feed(track, part);
        }
    }

    fn at(samples: &[f32], from: f64, to: f64) -> &[f32] {
        &samples[(from * RATE as f64) as usize..(to * RATE as f64) as usize]
    }

    fn close(f: &Follower, wanted: f64) {
        let got = f.position().unwrap_or(f64::NAN);
        assert!((got - wanted).abs() < 0.05, "{got} instead of {wanted}, {:?}", f.state);
    }

    #[test]
    fn finds_the_point_even_quieter_and_with_other_sounds() {
        let film = song(120, 7);
        let track = track(&film, 3);
        let mut f = Follower::new();
        let mut noise = Noise(99);
        let room: Vec<f32> = at(&film, 71.3, 76.0).iter().map(|s| s * 0.2 + 0.008 * noise.next()).collect();
        play(&mut f, &track, &room);
        assert_eq!(f.state, Playing::Following);
        close(&f, 76.0);
    }

    #[test]
    fn keeps_the_point_through_pauses_and_jumps() {
        let film = song(120, 11);
        let track = track(&film, 2);
        let mut f = Follower::new();
        play(&mut f, &track, at(&film, 10.0, 15.0));
        close(&f, 15.0);
        play(&mut f, &track, &vec![0.0; RATE * 8]);
        assert_eq!(f.state, Playing::Paused);
        assert!((f.position().unwrap() - 15.0).abs() < 0.15);
        play(&mut f, &track, at(&film, 15.0, 15.5));
        assert_eq!(f.state, Playing::Following);
        play(&mut f, &track, at(&film, 15.5, 18.0));
        close(&f, 18.0);
        play(&mut f, &track, at(&film, 90.0, 93.5));
        close(&f, 93.5);
        play(&mut f, &track, at(&film, 40.0, 43.5));
        close(&f, 43.5);
    }

    #[test]
    fn an_advert_is_not_the_video() {
        let film = song(60, 3);
        let track = track(&film, 2);
        let mut f = Follower::new();
        play(&mut f, &track, &song(10, 1234));
        assert_eq!((f.state, f.position()), (Playing::Searching, None));
        play(&mut f, &track, at(&film, 20.0, 25.0));
        close(&f, 25.0);
        play(&mut f, &track, &song(8, 777));
        assert_eq!(f.state, Playing::Searching);
        play(&mut f, &track, at(&film, 25.0, 29.0));
        close(&f, 29.0);
    }

    #[test]
    fn a_silent_scene_is_not_a_pause() {
        let mut film = song(20, 5);
        film.extend(vec![0.0; RATE * 6]);
        film.extend(song(20, 6));
        let track = track(&film, 2);
        let mut f = Follower::new();
        play(&mut f, &track, at(&film, 14.0, 24.0));
        assert_eq!(f.state, Playing::Following);
        close(&f, 24.0);
        play(&mut f, &track, at(&film, 24.0, 30.0));
        close(&f, 30.0);
    }

    #[test]
    fn a_repeated_jingle_waits_for_what_follows() {
        let jingle = song(5, 21);
        let mut film = jingle.clone();
        film.extend(song(30, 22));
        film.extend(&jingle);
        film.extend(song(30, 23));
        let track = track(&film, 2);
        let mut f = Follower::new();
        play(&mut f, &track, at(&film, 35.5, 39.5));
        assert_eq!(f.state, Playing::Searching);
        play(&mut f, &track, at(&film, 39.5, 44.0));
        close(&f, 44.0);
    }
}
