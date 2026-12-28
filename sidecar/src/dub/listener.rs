use super::audio::WavReader;
use crate::stt::native::Recognizer;
use crate::stt::ParakeetModel;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

pub const WORKER_ARG: &str = "listen-worker";
const TAG: &str = "KHEARD ";

pub type Passage = (String, f64, f64);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ear {
    Parakeet { encoder: PathBuf, decoder: PathBuf, joiner: PathBuf },
    SenseVoice { model: PathBuf, language: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub library: PathBuf,
    pub tokens: PathBuf,
    pub threads: usize,
    pub ear: Ear,
    pub passages: Vec<Passage>,
}

impl Job {
    fn load(&self) -> Result<Recognizer, String> {
        match &self.ear {
            Ear::Parakeet { encoder, decoder, joiner } => Recognizer::load(&ParakeetModel {
                library: self.library.clone(),
                encoder: encoder.clone(),
                decoder: decoder.clone(),
                joiner: joiner.clone(),
                tokens: self.tokens.clone(),
                threads: self.threads,
            }),
            Ear::SenseVoice { model, language } => Recognizer::load_sense_voice(&self.library, model, &self.tokens, language, self.threads),
        }
    }
}

pub fn run_worker(args: &[String]) -> i32 {
    match hear(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn hear(args: &[String]) -> Result<(), String> {
    let [job] = args else { return Err("wrong arguments".into()) };
    let text = fs::read_to_string(job).map_err(|e| e.to_string())?;
    let job: Job = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let recognizer = job.load()?;
    let mut open: Option<(&str, WavReader)> = None;
    for (name, start, seconds) in &job.passages {
        if open.as_ref().is_none_or(|(n, _)| n != name) {
            open = Some((name, WavReader::open(Path::new(name))?));
        }
        let Some((_, wav)) = open.as_mut() else { continue };
        let samples = wav.read_mono(*start, *seconds)?;
        println!("{TAG}{}", recognizer.detailed(&samples, wav.rate)?.replace(['\r', '\n'], " "));
    }
    Ok(())
}

pub fn parse_line(line: &str) -> Option<Value> {
    serde_json::from_str(line.strip_prefix(TAG)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_survives_the_trip_to_the_worker() {
        let job = Job {
            library: "/lib/a b.so".into(),
            tokens: "tokens.txt".into(),
            threads: 2,
            ear: Ear::SenseVoice { model: "m.onnx".into(), language: "ja".into() },
            passages: vec![("voice16.wav".into(), 1.5, 24.0)],
        };
        let text = serde_json::to_string(&job).unwrap();
        assert_eq!(serde_json::from_str::<Job>(&text).unwrap(), job);
    }

    #[test]
    fn only_tagged_lines_are_results() {
        assert_eq!(parse_line("KHEARD {\"text\": \"ciao\"}").unwrap()["text"], "ciao");
        assert!(parse_line("{\"text\": \"ciao\"}").is_none() && parse_line("KHEARD oops").is_none());
    }
}
