use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Mp4,
    #[default]
    Mkv,
}

impl Format {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "mp4" => Some(Self::Mp4),
            "mkv" | "" => Some(Self::Mkv),
            _ => None,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
        }
    }

    pub fn codecs(self, streams: &Streams) -> Vec<&'static str> {
        if self == Self::Mkv {
            return vec!["-c", "copy", "-c:a:0", "aac", "-b:a:0", "192k", "-c:s", "srt"];
        }
        let mut args = match streams.video() {
            Picture::H264 => vec!["-c:v", "copy"],
            Picture::Hevc => vec!["-c:v", "copy", "-tag:v", "hvc1"],
            Picture::Other { hdr: false } => vec!["-c:v", "libx264", "-preset", "veryfast", "-crf", "19", "-pix_fmt", "yuv420p", "-vf", EVEN],
            Picture::Other { hdr: true } => {
                vec!["-c:v", "libx265", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p10le", "-tag:v", "hvc1", "-vf", EVEN]
            }
        };
        args.extend(["-c:a:0", "aac", "-b:a:0", "192k"]);
        args.extend(if streams.audio.starts_with("aac") { &["-c:a:1", "copy"][..] } else { &["-c:a:1", "aac", "-b:a:1", "192k", "-ac:a:1", "2"][..] });
        args.extend(["-c:s", "mov_text", "-movflags", "+faststart"]);
        args
    }
}

const EVEN: &str = "scale=trunc(iw/2)*2:trunc(ih/2)*2";

#[derive(Debug, PartialEq, Eq)]
enum Picture {
    H264,
    Hevc,
    Other { hdr: bool },
}

#[derive(Debug, Default)]
pub struct Streams {
    video: String,
    audio: String,
}

impl Streams {
    pub fn read(report: &str) -> Self {
        let written = report.rsplit_once("Output #0").map_or("", |(_, r)| r);
        let find = |kind: &str| {
            let line = written.lines().filter(|l| l.trim_start().starts_with("Stream #")).find_map(|l| l.split_once(kind));
            line.map(|(_, rest)| rest.trim().to_string()).unwrap_or_default()
        };
        Self { video: find(" Video: "), audio: find(" Audio: ") }
    }

    fn video(&self) -> Picture {
        let v = self.video.as_str();
        let pixels = |names: &[&str]| names.iter().any(|n| v.contains(&format!(" {n}(")) || v.contains(&format!(" {n},")));
        if v.starts_with("h264") && pixels(&["yuv420p", "yuvj420p"]) {
            Picture::H264
        } else if v.starts_with("hevc") && pixels(&["yuv420p", "yuvj420p", "yuv420p10le"]) {
            Picture::Hevc
        } else {
            Picture::Other { hdr: v.contains("smpte2084") || v.contains("arib-std-b67") }
        }
    }

    pub fn converts(&self, format: Format) -> bool {
        format == Format::Mp4 && !self.video.is_empty() && matches!(self.video(), Picture::Other { .. })
    }
}

pub fn subtitles_off(path: &Path) -> io::Result<()> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let end = file.metadata()?.len();
    let Some((from, to)) = boxes(&mut file, 0, end)?.into_iter().find(|b| &b.0 == b"moov").map(|b| (b.1, b.2)) else {
        return Ok(());
    };
    for track in boxes(&mut file, from, to)?.into_iter().filter(|b| &b.0 == b"trak") {
        let inside = boxes(&mut file, track.1, track.2)?;
        let place = |kind: &[u8; 4]| inside.iter().find(|b| &b.0 == kind).map(|b| (b.1, b.2));
        let (Some(head), Some(media)) = (place(b"tkhd"), place(b"mdia")) else { continue };
        let Some(handler) = boxes(&mut file, media.0, media.1)?.into_iter().find(|b| &b.0 == b"hdlr") else { continue };
        let mut kind = [0u8; 4];
        file.seek(SeekFrom::Start(handler.1 + 8))?;
        file.read_exact(&mut kind)?;
        if matches!(&kind, b"sbtl" | b"text") {
            let mut flags = [0u8; 1];
            file.seek(SeekFrom::Start(head.0 + 3))?;
            file.read_exact(&mut flags)?;
            file.seek(SeekFrom::Start(head.0 + 3))?;
            file.write_all(&[flags[0] & !1])?;
        }
    }
    file.flush()
}

fn boxes(file: &mut (impl Read + Seek), mut at: u64, end: u64) -> io::Result<Vec<([u8; 4], u64, u64)>> {
    let mut found = Vec::new();
    while at + 8 <= end {
        file.seek(SeekFrom::Start(at))?;
        let mut head = [0u8; 8];
        file.read_exact(&mut head)?;
        let mut size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as u64;
        let mut start = at + 8;
        if size == 1 {
            let mut long = [0u8; 8];
            file.read_exact(&mut long)?;
            size = u64::from_be_bytes(long);
            start += 8;
        } else if size == 0 {
            size = end - at;
        }
        let Some(next) = at.checked_add(size).filter(|n| *n >= start && *n <= end) else { break };
        found.push(([head[4], head[5], head[6], head[7]], start, next));
        at = next;
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn streams(video: &str, audio: &str) -> Streams {
        Streams::read(&format!(
            "Input #0, x\n  Stream #0:0: Video: mpeg4, yuv420p\nOutput #0, null, to 'pipe:':\n  Stream #0:0(und): Video: {video}, 1920x1080 (default)\n  Stream #0:1: Audio: {audio}, 48000 Hz\n"
        ))
    }

    #[test]
    fn mp4_keeps_what_an_iphone_plays_and_converts_the_rest() {
        let args = |video: &str, audio: &str| Format::Mp4.codecs(&streams(video, audio)).join(" ");
        let phone = args("hevc (Main 10) (hvc1 / 0x31637668), yuv420p10le(tv, bt2020nc/bt2020/arib-std-b67)", "aac (LC) (mp4a / 0x6134706D)");
        assert!(phone.starts_with("-c:v copy -tag:v hvc1") && phone.contains("-c:a:1 copy"));
        assert!(args("h264 (High), yuv420p(tv, bt709, progressive)", "ac3").starts_with("-c:v copy -c:a:0"));
        assert!(args("h264 (High), yuv420p", "ac3").contains("-c:a:1 aac"));
        assert!(args("h264 (High 10), yuv420p10le(tv)", "aac").contains("libx264"));
        assert!(args("vp9 (Profile 0), yuv420p(tv, bt709)", "opus").contains("libx264"));
        assert!(args("av1 (Main), yuv420p10le(tv, bt2020nc/bt2020/smpte2084)", "opus").contains("libx265"));
        assert!(!Format::Mkv.codecs(&streams("vp9, yuv420p", "opus")).join(" ").contains("lib"));
    }

    #[test]
    fn only_a_picture_that_needs_it_is_converted() {
        assert!(streams("vp9, yuv420p", "opus").converts(Format::Mp4));
        assert!(!streams("vp9, yuv420p", "opus").converts(Format::Mkv));
        assert!(!streams("h264 (High), yuv420p", "opus").converts(Format::Mp4));
        assert!(!Streams::read("Output #0\n  Stream #0:0: Audio: mp3, 44100 Hz").converts(Format::Mp4));
    }

    #[test]
    fn subtitles_start_hidden() {
        let atom = |kind: &[u8; 4], body: &[u8]| [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat();
        let track = |kind: &[u8; 4]| {
            let handler = atom(b"hdlr", &[&[0; 8][..], kind, &[0; 4]].concat());
            atom(b"trak", &[atom(b"tkhd", &[0, 0, 0, 3, 9, 9]), atom(b"mdia", &handler)].concat())
        };
        let movie = |sound: Vec<u8>, words: Vec<u8>| [atom(b"ftyp", b"isom"), atom(b"moov", &[sound, words].concat()), atom(b"mdat", &[7; 20])].concat();
        let before = movie(track(b"soun"), track(b"sbtl"));
        let path = std::env::temp_dir().join(format!("katydid-subs-{}.mp4", std::process::id()));
        std::fs::write(&path, &before).unwrap();
        subtitles_off(&path).unwrap();
        let after = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let changed: Vec<(u8, u8)> = before.iter().zip(&after).filter(|(a, b)| a != b).map(|(a, b)| (*a, *b)).collect();
        assert_eq!((before.len(), changed), (after.len(), vec![(3, 2)]));
        assert!(after.windows(4).rposition(|w| w == [0, 0, 0, 2]) > after.windows(4).position(|w| w == b"soun"));
    }
}
