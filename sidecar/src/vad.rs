use crate::manifest::VadConfig;

#[cfg(test)]
#[derive(Debug, PartialEq)]
pub enum VadOutcome {
    Silence,
    Speech { wav: Vec<u8>, speech_ms: u32 },
}

#[derive(Debug, PartialEq)]
pub enum VadAudio {
    Silence,
    Pcm { sample_rate: u32, samples: Vec<i16>, trimmed: bool, speech_ms: u32 },
    Passthrough,
}

pub fn filter_audio(wav: &[u8], cfg: &VadConfig) -> VadAudio {
    let Some((sample_rate, channels, pcm_start, pcm_len)) = parse_pcm16_wav(wav) else {
        return VadAudio::Passthrough;
    };
    let samples = decode_mono_i16(&wav[pcm_start..pcm_start + pcm_len], channels);
    if samples.is_empty() || sample_rate == 0 {
        return VadAudio::Silence;
    }
    if !cfg.enabled {
        return VadAudio::Pcm { sample_rate, samples, trimmed: false, speech_ms: 0 };
    }

    let frame_samples = ((sample_rate as usize) * 30 / 1000).max(1);
    let mut voiced_frames = 0usize;
    let mut first_voiced: Option<usize> = None;
    let mut last_voiced: usize = 0;

    for (idx, chunk) in samples.chunks(frame_samples).enumerate() {
        let rms = frame_rms(chunk);
        if rms >= cfg.rms_threshold {
            voiced_frames += 1;
            if first_voiced.is_none() {
                first_voiced = Some(idx);
            }
            last_voiced = idx;
        }
    }

    let speech_ms = (voiced_frames * 30) as u32;
    if speech_ms < cfg.min_speech_ms {
        return VadAudio::Silence;
    }

    let pad_samples = ((sample_rate as usize) * (cfg.pad_ms as usize)) / 1000;
    let start = first_voiced.unwrap_or(0).saturating_mul(frame_samples).saturating_sub(pad_samples);
    let end = ((last_voiced + 1).saturating_mul(frame_samples) + pad_samples).min(samples.len());
    let trimmed = start > 0 || end < samples.len() || channels > 1;
    let sliced = if start == 0 && end == samples.len() {
        samples
    } else {
        samples[start..end].to_vec()
    };
    VadAudio::Pcm { sample_rate, samples: sliced, trimmed, speech_ms }
}

#[cfg(test)]
pub fn filter_wav(wav: &[u8], cfg: &VadConfig) -> VadOutcome {
    match filter_audio(wav, cfg) {
        VadAudio::Silence => VadOutcome::Silence,
        VadAudio::Passthrough => VadOutcome::Speech { wav: wav.to_vec(), speech_ms: 0 },
        VadAudio::Pcm { sample_rate, samples, speech_ms, .. } => {
            if !cfg.enabled {
                VadOutcome::Speech { wav: wav.to_vec(), speech_ms: 0 }
            } else {
                VadOutcome::Speech { wav: encode_mono_pcm16_wav(&samples, sample_rate), speech_ms }
            }
        }
    }
}

fn frame_rms(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sum = 0.0f64;
    for &s in samples {
        let v = (s as f64) / 32768.0;
        sum += v * v;
    }
    (sum / (samples.len() as f64)).sqrt() as f32
}

pub fn decode_pcm16(wav: &[u8]) -> Option<(u32, Vec<i16>)> {
    let (sample_rate, channels, start, len) = parse_pcm16_wav(wav)?;
    if sample_rate == 0 {
        return None;
    }
    Some((sample_rate, decode_mono_i16(&wav[start..start + len], channels)))
}

pub fn pcm16_to_f32(samples: &[i16]) -> Vec<f32> {
    samples.iter().map(|&s| s as f32 / 32768.0).collect()
}

pub fn mono_samples(wav: &[u8]) -> Option<(u32, Vec<f32>)> {
    let (sample_rate, samples) = decode_pcm16(wav)?;
    Some((sample_rate, pcm16_to_f32(&samples)))
}

fn parse_pcm16_wav(wav: &[u8]) -> Option<(u32, u16, usize, usize)> {
    if wav.len() < 44 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return None;
    }
    let mut i = 12usize;
    let mut sample_rate = 0u32;
    let mut channels = 0u16;
    let mut bits = 0u16;
    let mut fmt_tag = 0u16;
    while i + 8 <= wav.len() {
        let id = &wav[i..i + 4];
        let size = u32::from_le_bytes([wav[i + 4], wav[i + 5], wav[i + 6], wav[i + 7]]) as usize;
        let body = i + 8;
        if body + size > wav.len() {
            break;
        }
        if id == b"fmt " && size >= 16 {
            fmt_tag = u16::from_le_bytes([wav[body], wav[body + 1]]);
            channels = u16::from_le_bytes([wav[body + 2], wav[body + 3]]);
            sample_rate = u32::from_le_bytes([wav[body + 4], wav[body + 5], wav[body + 6], wav[body + 7]]);
            bits = u16::from_le_bytes([wav[body + 14], wav[body + 15]]);
        } else if id == b"data" && fmt_tag == 1 && bits == 16 && channels >= 1 {
            return Some((sample_rate, channels, body, size));
        }
        i = body + size + (size & 1);
    }
    None
}

fn decode_mono_i16(bytes: &[u8], channels: u16) -> Vec<i16> {
    let ch = channels as usize;
    let frame_bytes = ch * 2;
    let count = bytes.len() / frame_bytes;
    let mut out = Vec::with_capacity(count);
    for f in 0..count {
        let mut acc = 0i32;
        for c in 0..ch {
            let o = f * frame_bytes + c * 2;
            acc += i16::from_le_bytes([bytes[o], bytes[o + 1]]) as i32;
        }
        out.push((acc / (ch as i32)) as i16);
    }
    out
}

pub fn encode_mono_pcm16_wav(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> VadConfig {
        VadConfig { enabled: true, rms_threshold: 0.01, min_speech_ms: 150, pad_ms: 60 }
    }

    #[test]
    fn silence_is_filtered_out() {
        let silent = encode_mono_pcm16_wav(&vec![0i16; 16000], 16000);
        assert_eq!(filter_wav(&silent, &cfg()), VadOutcome::Silence);
    }

    #[test]
    fn trims_leading_and_trailing_silence() {
        let mut pcm = vec![0i16; 16000];
        for s in &mut pcm[6000..10000] {
            *s = 6000;
        }
        let wav = encode_mono_pcm16_wav(&pcm, 16000);
        match filter_wav(&wav, &cfg()) {
            VadOutcome::Speech { wav: trimmed, speech_ms } => {
                assert!(speech_ms >= 210);
                assert!(trimmed.len() < wav.len());
            }
            VadOutcome::Silence => panic!("expected speech"),
        }
    }
}
