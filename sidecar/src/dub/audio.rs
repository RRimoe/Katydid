use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

const HEADER: u64 = 44;

pub struct WavReader {
    file: File,
    data: u64,
    pub channels: usize,
    pub rate: u32,
    pub frames: u64,
}

impl WavReader {
    pub fn open(path: &Path) -> Result<Self, String> {
        let fail = |e: String| format!("{}: {e}", path.display());
        let mut file = File::open(path).map_err(|e| fail(e.to_string()))?;
        let size = file.metadata().map_err(|e| fail(e.to_string()))?.len();
        let mut riff = [0u8; 12];
        file.read_exact(&mut riff).map_err(|e| fail(e.to_string()))?;
        if &riff[0..4] != b"RIFF" || &riff[8..12] != b"WAVE" {
            return Err(fail("not a WAV file".into()));
        }
        let (mut channels, mut rate, mut bits, mut at) = (0usize, 0u32, 0u16, 12u64);
        while at + 8 <= size {
            let mut head = [0u8; 8];
            file.seek(SeekFrom::Start(at)).and_then(|_| file.read_exact(&mut head)).map_err(|e| fail(e.to_string()))?;
            let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as u64;
            if &head[0..4] == b"fmt " {
                let mut f = [0u8; 16];
                file.read_exact(&mut f).map_err(|e| fail(e.to_string()))?;
                channels = u16::from_le_bytes([f[2], f[3]]) as usize;
                rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
                bits = u16::from_le_bytes([f[14], f[15]]);
            } else if &head[0..4] == b"data" {
                if bits != 16 || channels == 0 || rate == 0 {
                    return Err(fail("only 16-bit PCM is supported".into()));
                }
                let data = at + 8;
                let available = size.saturating_sub(data);
                let bytes = if len == 0 || len > available { available } else { len };
                return Ok(Self { file, data, channels, rate, frames: bytes / (channels as u64 * 2) });
            }
            at += 8 + len + (len & 1);
        }
        Err(fail("no audio data".into()))
    }

    pub fn seconds(&self) -> f64 {
        self.frames as f64 / self.rate as f64
    }

    pub fn read(&mut self, start: u64, count: usize) -> Result<Vec<i16>, String> {
        let start = start.min(self.frames);
        let count = (count as u64).min(self.frames - start) as usize;
        let frame = self.channels as u64 * 2;
        let mut bytes = vec![0u8; count * frame as usize];
        self.file
            .seek(SeekFrom::Start(self.data + start * frame))
            .and_then(|_| self.file.read_exact(&mut bytes))
            .map_err(|e| format!("WAV read failed: {e}"))?;
        Ok(bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect())
    }

    pub fn read_mono(&mut self, start_seconds: f64, seconds: f64) -> Result<Vec<f32>, String> {
        let start = (start_seconds.max(0.0) * self.rate as f64) as u64;
        let channels = self.channels;
        let raw = self.read(start, (seconds.max(0.0) * self.rate as f64) as usize)?;
        Ok(raw
            .chunks_exact(channels)
            .map(|f| f.iter().map(|&s| s as f32).sum::<f32>() / channels as f32 / 32768.0)
            .collect())
    }
}

pub struct WavWriter {
    out: BufWriter<File>,
    channels: usize,
    rate: u32,
    pub frames: u64,
}

impl WavWriter {
    pub fn resume(path: &Path, channels: usize, rate: u32, frames: u64) -> Result<Self, String> {
        let fail = |e: std::io::Error| format!("{}: {e}", path.display());
        let mut file = OpenOptions::new().write(true).create(true).truncate(false).open(path).map_err(fail)?;
        let end = HEADER + frames * channels as u64 * 2;
        file.set_len(end).and_then(|_| file.seek(SeekFrom::Start(end))).map_err(fail)?;
        let mut w = Self { out: BufWriter::new(file), channels, rate, frames };
        w.finish()?;
        Ok(w)
    }

    pub fn write(&mut self, samples: &[i16]) -> Result<(), String> {
        for s in samples {
            self.out.write_all(&s.to_le_bytes()).map_err(|e| format!("WAV write failed: {e}"))?;
        }
        self.frames += (samples.len() / self.channels) as u64;
        Ok(())
    }

    pub fn finish(&mut self) -> Result<(), String> {
        let bytes = (self.frames * self.channels as u64 * 2).min(u32::MAX as u64 - 36) as u32;
        let mut h = Vec::with_capacity(HEADER as usize);
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&(bytes + 36).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&(self.channels as u16).to_le_bytes());
        h.extend_from_slice(&self.rate.to_le_bytes());
        h.extend_from_slice(&(self.rate * self.channels as u32 * 2).to_le_bytes());
        h.extend_from_slice(&(self.channels as u16 * 2).to_le_bytes());
        h.extend_from_slice(&16u16.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&bytes.to_le_bytes());
        let end = HEADER + self.frames * self.channels as u64 * 2;
        self.out
            .flush()
            .and_then(|_| self.out.seek(SeekFrom::Start(0)))
            .and_then(|_| self.out.write_all(&h))
            .and_then(|_| self.out.seek(SeekFrom::Start(end)))
            .and_then(|_| self.out.flush())
            .map_err(|e| format!("WAV write failed: {e}"))
    }
}

pub fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / samples.len() as f64).sqrt() as f32
}

pub fn voiced_rms(samples: &[f32], rate: u32) -> f32 {
    let frame = (rate as usize / 50).max(1);
    let mut levels: Vec<f32> = samples.chunks(frame).map(rms).collect();
    levels.sort_by(|a, b| b.total_cmp(a));
    let loud = &levels[..levels.len().div_ceil(2)];
    if loud.is_empty() {
        return 0.0;
    }
    (loud.iter().map(|l| l * l).sum::<f32>() / loud.len() as f32).sqrt()
}

pub fn trim_silence(samples: &[f32], rate: u32) -> &[f32] {
    let frame = (rate as usize / 100).max(1);
    let floor = (voiced_rms(samples, rate) * 0.06).max(0.0015);
    let loud = |c: &[f32]| rms(c) > floor;
    let Some(first) = samples.chunks(frame).position(loud) else { return &[] };
    let last = samples.chunks(frame).rposition(loud).unwrap_or(first);
    let start = (first * frame).saturating_sub(frame * 2);
    let end = ((last + 1) * frame + frame * 5).min(samples.len());
    &samples[start..end]
}

pub fn fade_edges(samples: &mut [f32], frames: usize) {
    let frames = frames.min(samples.len() / 2);
    let last = samples.len();
    for i in 0..frames {
        let gain = i as f32 / frames as f32;
        samples[i] *= gain;
        samples[last - 1 - i] *= gain;
    }
}

pub fn quiet_cuts(levels: &[f32], frame_seconds: f64, longest: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let max = (longest / frame_seconds) as usize;
    let min = max / 2;
    let mut start = 0;
    while start < levels.len() {
        let end = if levels.len() - start <= max {
            levels.len()
        } else {
            let window = 7;
            (start + min..start + max)
                .min_by(|&a, &b| {
                    let around = |i: usize| levels[i.saturating_sub(window)..(i + window).min(levels.len())].iter().sum::<f32>();
                    around(a).total_cmp(&around(b))
                })
                .unwrap_or(start + max)
        };
        out.push((start as f64 * frame_seconds, end as f64 * frame_seconds));
        start = end;
    }
    out
}

pub fn pitch(samples: &[f32], rate: u32) -> Option<f32> {
    let step = (rate / 8000).max(1) as usize;
    let low: Vec<f32> = samples.chunks_exact(step).map(|c| c.iter().sum::<f32>() / step as f32).collect();
    let rate = rate as f32 / step as f32;
    let (shortest, longest) = ((rate / 400.0) as usize, (rate / 70.0) as usize);
    let frame = longest * 2;
    let loud = voiced_rms(&low, rate as u32) * 0.5;
    let mut found: Vec<f32> = Vec::new();
    for c in low.chunks_exact(frame) {
        if rms(c) < loud {
            continue;
        }
        let score = |lag: usize| {
            let (a, b) = (&c[..frame - lag], &c[lag..]);
            let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
            let norm = (a.iter().map(|x| x * x).sum::<f32>() * b.iter().map(|x| x * x).sum::<f32>()).sqrt();
            if norm > 0.0 { dot / norm } else { 0.0 }
        };
        let scores: Vec<f32> = (shortest..=longest).map(score).collect();
        let top = scores.iter().cloned().fold(0.0, f32::max);
        if top < 0.6 {
            continue;
        }
        if let Some(i) = (1..scores.len() - 1).find(|&i| scores[i] >= top * 0.92 && scores[i] >= scores[i - 1] && scores[i] >= scores[i + 1]) {
            found.push(rate / (shortest + i) as f32);
        }
    }
    if found.len() < 3 {
        return None;
    }
    found.sort_by(f32::total_cmp);
    Some(found[found.len() / 2])
}

pub struct Placed {
    pub start: u64,
    pub samples: Vec<f32>,
    pub gain: f32,
}

pub struct VoiceGate {
    pub muted: Vec<(u64, u64)>,
    pub fade: u64,
}

impl VoiceGate {
    pub fn new(mut spans: Vec<(u64, u64)>, fade: u64) -> Self {
        spans.sort_unstable();
        let mut muted: Vec<(u64, u64)> = Vec::new();
        for (a, b) in spans {
            match muted.last_mut() {
                Some(last) if a <= last.1 + fade * 2 => last.1 = last.1.max(b),
                _ => muted.push((a, b)),
            }
        }
        Self { muted, fade }
    }

    pub fn gain(&self, at: u64) -> f32 {
        let i = self.muted.partition_point(|s| s.1 + self.fade <= at);
        let Some(&(start, end)) = self.muted.get(i) else { return 1.0 };
        if at >= start && at < end {
            0.0
        } else if at < start {
            ((start - at) as f32 / self.fade.max(1) as f32).min(1.0)
        } else {
            ((at - end) as f32 / self.fade.max(1) as f32).min(1.0)
        }
    }
}

const ROOM_REACH: f64 = 10.0;
const ROOM_FRAMES: usize = 25;
const ROOM_BELOW_VOICE: f32 = 0.1;
const LOUD_NOISE: f32 = 4.0;
const MOSTLY_MUSIC: f64 = 0.5;

pub struct RoomTone {
    gains: Vec<f32>,
    step: f64,
}

impl RoomTone {
    pub fn new(voice: &[f32], back: &[f32], step: f64, lines: &[(f64, f64)]) -> Self {
        let count = voice.len().min(back.len());
        let frame = |at: f64| ((at / step + 1e-6) as usize).min(count);
        let mut talking = vec![false; count];
        for &(a, b) in lines {
            talking[frame(a)..frame(b)].fill(true);
        }
        let mut gains = vec![1.0f32; count];
        for &(a, b) in lines {
            let (from, to) = (frame(a), frame(b));
            let level = {
                let mut levels = voice[from..to].to_vec();
                levels.sort_by(|x, y| y.total_cmp(x));
                levels.get(levels.len() / 4).copied().unwrap_or(0.0)
            };
            let around = frame((a - ROOM_REACH).max(0.0))..frame(b + ROOM_REACH);
            let mut room: Vec<f32> = around.filter(|&i| !talking[i] && voice[i] < level * ROOM_BELOW_VOICE).map(|i| back[i]).collect();
            if room.len() < ROOM_FRAMES {
                continue;
            }
            room.sort_by(f32::total_cmp);
            let most = room[room.len() * 4 / 5] * 1.4;
            if most > level * ROOM_BELOW_VOICE {
                continue;
            }
            let leak = |i: &usize| back[*i] > most && back[*i] < level * LOUD_NOISE;
            let loud = |i: &usize| back[*i] > most.max(level * ROOM_BELOW_VOICE);
            if (from..to).filter(loud).count() as f64 > (to - from) as f64 * MOSTLY_MUSIC {
                continue;
            }
            for i in (from..to).filter(leak) {
                gains[i] = gains[i].min(most / back[i]);
            }
        }
        Self { gains, step }
    }

    pub fn quiet(&self, at: u64, channels: usize, rate: u32, samples: &mut [i16]) {
        let gain = |i: usize| {
            let near = &self.gains[i.saturating_sub(1).min(self.gains.len())..(i + 2).min(self.gains.len())];
            near.iter().copied().fold(1.0, f32::min)
        };
        for (n, frame) in samples.chunks_mut(channels).enumerate() {
            let place = ((at + n as u64) as f64 / rate as f64 / self.step - 0.5).max(0.0);
            let (i, part) = (place as usize, place.fract() as f32);
            let g = gain(i) * (1.0 - part) + gain(i + 1) * part;
            if g < 1.0 {
                frame.iter_mut().for_each(|s| *s = (*s as f32 * g) as i16);
            }
        }
    }
}

pub fn mix_block(at: u64, channels: usize, music: &[i16], voices: &[i16], gate: &VoiceGate, lines: &[&Placed]) -> Vec<i16> {
    let frames = music.len() / channels;
    let mut out: Vec<f32> = music.iter().map(|&s| s as f32).collect();
    for f in 0..frames {
        let g = gate.gain(at + f as u64);
        if g > 0.0 {
            for c in 0..channels {
                out[f * channels + c] += voices.get(f * channels + c).copied().unwrap_or(0) as f32 * g;
            }
        }
    }
    let end = at + frames as u64;
    for line in lines {
        let from = line.start.max(at);
        let to = (line.start + line.samples.len() as u64).min(end);
        for p in from..to {
            let s = line.samples[(p - line.start) as usize] * line.gain * 32768.0;
            for c in 0..channels {
                out[(p - at) as usize * channels + c] += s;
            }
        }
    }
    out.iter().map(|&s| soft_clip(s)).collect()
}

fn soft_clip(s: f32) -> i16 {
    const KNEE: f32 = 26_000.0;
    let room = 32_700.0 - KNEE;
    let a = s.abs();
    let shaped = if a <= KNEE { a } else { KNEE + room * ((a - KNEE) / room).tanh() };
    (shaped * s.signum()) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, rate: u32, seconds: f32) -> Vec<f32> {
        (0..(rate as f32 * seconds) as usize)
            .map(|i| {
                let t = i as f32 / rate as f32 * hz * std::f32::consts::TAU;
                0.3 * t.sin() + 0.15 * (2.0 * t).sin() + 0.1 * (3.0 * t).sin()
            })
            .collect()
    }

    #[test]
    fn wav_files_resume_where_they_stopped() {
        let path = std::env::temp_dir().join(format!("katydid-dub-wav-{}.wav", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut w = WavWriter::resume(&path, 2, 44100, 0).unwrap();
        w.write(&[1, 2, 3, 4, 5, 6]).unwrap();
        w.finish().unwrap();
        drop(w);
        let mut w = WavWriter::resume(&path, 2, 44100, 2).unwrap();
        w.write(&[9, 9]).unwrap();
        w.finish().unwrap();
        drop(w);
        let mut r = WavReader::open(&path).unwrap();
        assert_eq!((r.channels, r.rate, r.frames), (2, 44100, 3));
        assert_eq!(r.read(0, 10).unwrap(), [1, 2, 3, 4, 9, 9]);
        assert_eq!(r.read(2, 1).unwrap(), [9, 9]);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn finds_the_pitch_of_a_voice() {
        for hz in [95.0f32, 120.0, 210.0] {
            let p = pitch(&tone(hz, 44100, 1.0), 44100).unwrap();
            assert!((p - hz).abs() / hz < 0.05, "{hz} heard as {p}");
        }
        assert!(pitch(&vec![0.0; 44100], 44100).is_none());
    }

    #[test]
    fn trims_only_the_silence_around_speech() {
        let mut s = vec![0.0; 24000];
        s.extend(tone(150.0, 24000, 1.0));
        s.extend(vec![0.0; 24000]);
        let t = trim_silence(&s, 24000).len() as f32 / 24000.0;
        assert!((1.0..1.12).contains(&t), "{t}");
        assert!(trim_silence(&vec![0.0; 1000], 24000).is_empty());
    }

    #[test]
    fn cuts_fall_in_the_quiet_parts() {
        let mut levels = vec![1.0f32; 3000];
        for l in &mut levels[800..830] {
            *l = 0.0;
        }
        let cuts = quiet_cuts(&levels, 0.02, 20.0);
        assert!((16.0..16.7).contains(&cuts[0].1), "{:?}", cuts[0]);
        assert_eq!(cuts.last().unwrap().1, 60.0);
        assert!(cuts.windows(2).all(|p| p[0].1 == p[1].0));
        assert!(cuts.iter().all(|c| c.1 - c.0 <= 20.01));
    }

    #[test]
    fn the_old_voice_left_in_a_quiet_room_goes_down_but_music_stays() {
        let mut voice = vec![0.0f32; 300];
        voice[100..200].fill(0.05);
        let mut back = vec![0.0005f32; 300];
        back[150..160].fill(0.02);
        let room = RoomTone::new(&voice, &back, 0.02, &[(2.0, 4.0)]);
        let level = |room: &RoomTone, at: f64| {
            let mut s = [10_000i16; 2];
            room.quiet((at * 1000.0) as u64, 2, 1000, &mut s);
            s[0]
        };
        assert!(level(&room, 3.1) < 500);
        assert_eq!((level(&room, 2.5), level(&room, 1.0), level(&room, 5.9)), (10_000, 10_000, 10_000));
        let music = RoomTone::new(&voice, &[0.03; 300], 0.02, &[(2.0, 4.0)]);
        assert_eq!(level(&music, 3.1), 10_000);
        back[100..200].fill(0.03);
        let song = RoomTone::new(&voice, &back, 0.02, &[(2.0, 4.0)]);
        assert_eq!(level(&song, 3.1), 10_000);
        back[100..200].fill(0.0005);
        back[150..152].fill(0.5);
        let slam = RoomTone::new(&voice, &back, 0.02, &[(2.0, 4.0)]);
        assert_eq!(level(&slam, 3.02), 10_000);
    }

    #[test]
    fn dubbed_lines_replace_the_original_voice_only_where_they_play() {
        let gate = VoiceGate::new(vec![(10, 20)], 2);
        assert_eq!((gate.gain(0), gate.gain(9), gate.gain(10), gate.gain(19), gate.gain(21), gate.gain(30)), (1.0, 0.5, 0.0, 0.0, 0.5, 1.0));
        let line = Placed { start: 12, samples: vec![0.5; 4], gain: 1.0 };
        let out = mix_block(0, 1, &[100; 30], &[1000; 30], &gate, &[&line]);
        assert_eq!((out[0], out[11], out[12], out[16], out[29]), (1100, 100, 16484, 100, 1100));
        let tail = mix_block(14, 1, &[100; 4], &[1000; 4], &gate, &[&line]);
        assert_eq!(tail, [16484, 16484, 100, 100]);
    }
}
