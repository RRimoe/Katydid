use super::audio::WavReader;
use crate::tts::native::SpeakerEmbedder;
use std::fs;
use std::path::Path;

pub const WORKER_ARG: &str = "speaker-worker";
const SAME_VOICE: f32 = 0.27;
const RELIABLE_SECONDS: f64 = 1.2;
const MOST_COMPARED: usize = 3000;
const TAG: &str = "KVOICE ";

pub fn run_worker(args: &[String]) -> i32 {
    match compare(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn compare(args: &[String]) -> Result<(), String> {
    let [library, model, threads, spans] = args else { return Err("wrong arguments".into()) };
    let embedder = SpeakerEmbedder::load(Path::new(library), Path::new(model), threads.parse().unwrap_or(2))?;
    let spans = fs::read_to_string(spans).map_err(|e| e.to_string())?;
    let spans: Vec<(String, f64, f64)> = serde_json::from_str(&spans).map_err(|e| e.to_string())?;
    let mut open: Option<(String, WavReader)> = None;
    for (name, start, end) in spans {
        if open.as_ref().is_none_or(|(n, _)| *n != name) {
            open = Some((name.clone(), WavReader::open(Path::new(&name))?));
        }
        let Some((_, wav)) = open.as_mut() else { continue };
        let samples = wav.read_mono(start, (end - start).min(12.0))?;
        let voice = embedder.embed(&samples, wav.rate);
        println!("{TAG}{}", serde_json::to_string(&voice).map_err(|e| e.to_string())?);
    }
    Ok(())
}

pub fn parse_output(lines: &[String]) -> Vec<Option<Vec<f32>>> {
    lines
        .iter()
        .filter_map(|l| l.strip_prefix(TAG))
        .map(|l| serde_json::from_str::<Option<Vec<f32>>>(l).ok().flatten().and_then(unit))
        .collect()
}

fn unit(v: Vec<f32>) -> Option<Vec<f32>> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    (norm > 0.0 && norm.is_finite()).then(|| v.iter().map(|x| x / norm).collect())
}

pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

pub fn group(voices: &[Option<Vec<f32>>], seconds: &[f64]) -> Vec<usize> {
    let mut solid: Vec<usize> = (0..voices.len()).filter(|&i| voices[i].is_some() && seconds[i] >= RELIABLE_SECONDS).collect();
    if solid.is_empty() {
        solid = (0..voices.len()).filter(|&i| voices[i].is_some()).collect();
    }
    solid.sort_by(|&a, &b| seconds[b].total_cmp(&seconds[a]));
    solid.truncate(MOST_COMPARED);
    let vectors: Vec<&[f32]> = solid.iter().filter_map(|&i| voices[i].as_deref()).collect();
    let labels = agglomerate(&vectors);
    let count = labels.iter().max().map_or(0, |m| m + 1);
    let mut centers: Vec<Vec<f32>> = vec![Vec::new(); count];
    for (v, &l) in vectors.iter().zip(&labels) {
        let c = &mut centers[l];
        c.resize(v.len(), 0.0);
        c.iter_mut().zip(*v).for_each(|(a, b)| *a += b);
    }
    let centers: Vec<Vec<f32>> = centers.into_iter().map(|c| unit(c).unwrap_or_default()).collect();
    let mut out: Vec<Option<usize>> = vec![None; voices.len()];
    for (&i, &l) in solid.iter().zip(&labels) {
        out[i] = Some(l);
    }
    for i in 0..voices.len() {
        if out[i].is_none() {
            out[i] = voices[i].as_ref().and_then(|v| {
                (0..centers.len())
                    .map(|c| (c, dot(v, &centers[c])))
                    .filter(|(_, s)| *s >= SAME_VOICE)
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(c, _)| c)
            });
        }
    }
    let known = out.clone();
    (0..out.len())
        .map(|i| {
            let near = (1..=out.len()).flat_map(|d| [i.checked_sub(d), Some(i + d)]).flatten();
            known[i].or_else(|| near.filter_map(|j| known.get(j).copied().flatten()).next()).unwrap_or(0)
        })
        .collect()
}

fn agglomerate(vectors: &[&[f32]]) -> Vec<usize> {
    let n = vectors.len();
    let mut sims = vec![f32::MIN; n * n];
    for i in 0..n {
        for j in 0..i {
            let s = dot(vectors[i], vectors[j]);
            sims[i * n + j] = s;
            sims[j * n + i] = s;
        }
    }
    let mut size = vec![1.0f32; n];
    let mut alive = vec![true; n];
    let mut parent: Vec<usize> = (0..n).collect();
    let nearest = |sims: &[f32], alive: &[bool], i: usize| {
        (0..n).filter(|&j| j != i && alive[j]).max_by(|&a, &b| sims[i * n + a].total_cmp(&sims[i * n + b]))
    };
    let mut best: Vec<Option<usize>> = (0..n).map(|i| nearest(&sims, &alive, i)).collect();
    while let Some((a, b)) = (0..n)
        .filter(|&i| alive[i])
        .filter_map(|i| best[i].map(|j| (i, j)))
        .max_by(|x, y| sims[x.0 * n + x.1].total_cmp(&sims[y.0 * n + y.1]))
        .filter(|&(a, b)| sims[a * n + b] >= SAME_VOICE)
    {
        for k in (0..n).filter(|&k| alive[k] && k != a && k != b) {
            let s = (sims[a * n + k] * size[a] + sims[b * n + k] * size[b]) / (size[a] + size[b]);
            sims[a * n + k] = s;
            sims[k * n + a] = s;
        }
        size[a] += size[b];
        alive[b] = false;
        parent[b] = a;
        for i in (0..n).filter(|&i| alive[i]) {
            if i == a || best[i] == Some(a) || best[i] == Some(b) {
                best[i] = nearest(&sims, &alive, i);
            } else if best[i].is_some_and(|j| sims[i * n + a] > sims[i * n + j]) {
                best[i] = Some(a);
            }
        }
    }
    let root = |mut i: usize| {
        while parent[i] != i {
            i = parent[i];
        }
        i
    };
    let mut names: Vec<usize> = Vec::new();
    (0..n)
        .map(|i| {
            let r = root(i);
            names.iter().position(|&x| x == r).unwrap_or_else(|| {
                names.push(r);
                names.len() - 1
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(who: usize, wobble: f32, i: usize) -> Option<Vec<f32>> {
        let mut v = vec![0.0; 24];
        v[who] = 1.0;
        v[8 + i % 16] = wobble;
        unit(v)
    }

    #[test]
    fn lines_are_grouped_by_voice() {
        let who = [0, 1, 0, 2, 1, 0, 2, 2, 1];
        let voices: Vec<_> = who.iter().enumerate().map(|(i, &w)| voice(w, 1.1, i)).collect();
        let labels = group(&voices, &[2.0; 9]);
        for i in 0..9 {
            for j in 0..9 {
                assert_eq!(who[i] == who[j], labels[i] == labels[j], "{i} {j}: {labels:?}");
            }
        }
    }

    #[test]
    fn brief_or_unclear_lines_follow_the_closest_voice() {
        let voices = vec![voice(0, 0.3, 0), voice(1, 0.3, 1), voice(1, 0.9, 2), None, voice(5, 0.0, 0)];
        let labels = group(&voices, &[3.0, 3.0, 0.5, 0.3, 0.4]);
        assert_eq!(labels[2], labels[1]);
        assert_eq!((labels[3], labels[4]), (labels[1], labels[1]));
        assert_ne!(labels[0], labels[1]);
        assert_eq!(group(&[None, None], &[1.0, 1.0]), [0, 0]);
        assert!(group(&[], &[]).is_empty());
    }

    #[test]
    fn output_lines_become_vectors() {
        let out = ["noise".to_string(), "KVOICE [3.0,4.0]".into(), "KVOICE null".into()];
        assert_eq!(parse_output(&out), [Some(vec![0.6, 0.8]), None]);
    }
}
