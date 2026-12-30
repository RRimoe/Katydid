use super::scripts;
use super::timing::{Sound, Span};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

pub const SENTENCE_GAP: f64 = 0.7;
pub const MERGE_GAP: f64 = 0.45;
pub const THOUGHT_GAP: f64 = 1.2;
const BROKEN_GAP: f64 = 1.5;
const FRAGMENT_WORDS: usize = 2;
const BRIEF_WORDS: usize = 3;
const MOSTLY_SPOKEN: f64 = 0.55;
const LOW_VOICE: f32 = 145.0;
const HIGH_VOICE: f32 = 155.0;
pub const SHORT_LINE: f64 = 1.4;
const FASTEST_SPEECH: f64 = 10.0;
pub const MAX_LINE: f64 = 11.0;
pub const MAX_TEMPO: f64 = 1.3;
pub const GOOD_TEMPO: f64 = 1.12;
const TOO_SHORT: f64 = 0.72;
const ENOUGH_TAKES: usize = 8;
const CLEAR_ENOUGH: f64 = 0.8;
pub const SAME_TONE: f64 = 1.0;
pub const NEAR_TONE: f64 = 2.5;
const TONE_COST: f64 = 0.1;
const WORST_TONE: f64 = 6.0;
pub const CONVERTIBLE: f64 = 1.2;
const WORTH_CONVERTING: f64 = 0.06;
const CLARITY_LOST: f64 = 0.1;
pub const EARLY: f64 = 0.88;
const FULL_WORDS: usize = 8;
const FULLEST: f64 = 1.05;
const WORTH_MORE: f64 = 1.08;
const STEM: usize = 4;
pub const LINE_SPACING: f64 = 0.08;
pub const MAX_OVERRUN: f64 = 0.8;

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Take {
    pub audio: String,
    pub text: String,
    pub seconds: f64,
    pub drift: f64,
    #[serde(default)]
    pub clarity: Option<f64>,
    #[serde(default)]
    pub likeness: Option<f64>,
    #[serde(default)]
    pub words: Vec<f64>,
    #[serde(default)]
    pub missing: f64,
    #[serde(default)]
    pub tone: f64,
}

pub fn tone_apart(voice: Option<f32>, original: Option<f32>) -> f64 {
    voice.zip(original).map_or(0.0, |(a, b)| (12.0 * (a as f64 / b as f64).log2().abs()).min(WORST_TONE))
}

impl Take {
    pub fn clear(&self) -> bool {
        self.clarity.is_none_or(|c| c >= CLEAR_ENOUGH)
    }

    pub fn improves(&self, raw: &Take) -> bool {
        let closer = self.likeness.unwrap_or(0.0) - raw.likeness.unwrap_or(0.0);
        let lost = raw.clarity.unwrap_or(1.0) - self.clarity.unwrap_or(1.0);
        closer >= WORTH_CONVERTING && lost <= CLARITY_LOST
    }

    pub fn score(&self) -> f64 {
        let clarity = self.clarity.unwrap_or(1.0);
        let muddled = if self.clear() { 0.0 } else { 1.0 };
        clarity.min(0.95) + self.likeness.unwrap_or(0.0) * 0.8 - self.drift * 0.7 - self.missing * 0.5 - (self.tone - SAME_TONE).max(0.0) * TONE_COST - muddled
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub start: f64,
    pub end: f64,
    pub speaker: usize,
    pub text: String,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub translation: String,
    #[serde(default)]
    pub translated: bool,
    #[serde(default)]
    pub phrases: Vec<Span>,
    #[serde(default)]
    pub tried: usize,
    #[serde(default)]
    pub takes: Vec<Take>,
}

impl Line {
    pub fn seconds(&self) -> f64 {
        (self.end - self.start).max(0.1)
    }

    pub fn voiced(&self) -> f64 {
        self.spans().iter().map(|p| p.1 - p.0).sum()
    }

    pub fn missing(&self, seconds: f64) -> f64 {
        (1.0 - seconds / self.voiced().max(0.1)).max(0.0)
    }

    pub fn best(&self) -> Option<&Take> {
        self.takes.iter().max_by(|a, b| a.score().total_cmp(&b.score()))
    }

    pub fn spans(&self) -> Vec<Span> {
        if self.phrases.is_empty() {
            vec![(self.start, self.end)]
        } else {
            self.phrases.clone()
        }
    }
}

pub fn words_from_asr(result: &Value, offset: f64) -> Vec<Word> {
    let empty = Vec::new();
    let list = |k: &str| result.get(k).and_then(|v| v.as_array()).unwrap_or(&empty);
    let (tokens, starts, lengths) = (list("tokens"), list("timestamps"), list("durations"));
    let mut words: Vec<Word> = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        let (Some(token), Some(start)) = (token.as_str(), starts.get(i).and_then(|v| v.as_f64())) else {
            continue;
        };
        let start = offset + start;
        let end = start + lengths.get(i).and_then(|v| v.as_f64()).unwrap_or(0.08);
        let piece = token.trim_start_matches([' ', '▁']);
        let sign = piece.chars().next().is_some_and(|c| scripts::unspaced(c) && c.is_alphanumeric());
        let begins = sign || token.starts_with(' ') || token.starts_with('▁') || words.is_empty();
        if begins {
            words.push(Word { start, end, text: piece.to_string() });
        } else if let Some(w) = words.last_mut() {
            w.text.push_str(piece);
            w.end = w.end.max(end);
        }
    }
    words.retain(|w| !w.text.trim().is_empty());
    for w in &mut words {
        w.end = w.end.min(w.start + 0.35 + 0.11 * w.text.chars().count() as f64);
    }
    words
}

pub fn ends_sentence(word: &str) -> bool {
    let t = word.trim_end_matches(['"', '\'', '”', '’', ')', '»']);
    t.ends_with(['.', '!', '?', '…', '。', '！', '？']) && !is_abbreviation(t)
}

fn is_abbreviation(word: &str) -> bool {
    matches!(word.to_lowercase().as_str(), "mr." | "mrs." | "ms." | "dr." | "st." | "vs." | "sig." | "dott." | "etc.")
}

fn split_long(words: Vec<Word>) -> Vec<Vec<Word>> {
    let seconds = |w: &[Word]| w.last().map_or(0.0, |l| l.end) - w.first().map_or(0.0, |f| f.start);
    if seconds(&words) <= MAX_LINE || words.len() < 6 {
        return vec![words];
    }
    let total = seconds(&words);
    let begin = words[0].start;
    let cut = (2..words.len() - 2)
        .max_by(|&a, &b| {
            let score = |i: usize| {
                let gap = words[i].start - words[i - 1].end;
                let comma = if words[i - 1].text.ends_with([',', ';', ':', '、', '，']) { 0.6 } else { 0.0 };
                let off_center = ((words[i].start - begin) / total - 0.5).abs();
                gap + comma - off_center * 1.5
            };
            score(a).total_cmp(&score(b))
        })
        .unwrap_or(words.len() / 2);
    let mut head = words;
    let tail = head.split_off(cut);
    let mut out = split_long(head);
    out.extend(split_long(tail));
    out
}

pub fn build_lines(words: &[Word], sound: &Sound) -> Vec<Line> {
    let breaks = sound.breaks(words);
    let mut units: Vec<Vec<Word>> = Vec::new();
    let mut cur: Vec<Word> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        cur.push(w.clone());
        let gap = words.get(i + 1).map(|n| n.start - w.end).unwrap_or(f64::MAX);
        if ends_sentence(&w.text) || gap >= SENTENCE_GAP || breaks[i] {
            units.push(std::mem::take(&mut cur));
        }
    }
    units
        .into_iter()
        .flat_map(split_long)
        .filter_map(|unit| {
            let (first, last) = (unit.first()?, unit.last()?);
            let text = scripts::joined(unit.iter().map(|w| w.text.as_str()));
            Some(Line { start: first.start, end: last.end, text, ..Default::default() })
        })
        .collect()
}

fn goes_on(text: &str) -> bool {
    text.chars().find(|c| c.is_alphabetic()).is_some_and(|c| !c.is_uppercase())
}

pub struct Chances {
    scores: Vec<(usize, f64)>,
}

impl Chances {
    pub fn new(lines: &[Line]) -> Self {
        Self { scores: lines.iter().flat_map(|l| l.takes.iter().map(|t| (l.speaker, t.score()))).collect() }
    }

    pub fn gain(&self, line: &Line) -> f64 {
        let Some(best) = line.best().map(Take::score) else { return f64::MAX };
        let own: Vec<f64> = self.scores.iter().filter(|(s, _)| *s == line.speaker).map(|(_, x)| *x).collect();
        let scores = if own.len() >= ENOUGH_TAKES { own } else { self.scores.iter().map(|(_, x)| *x).collect() };
        scores.iter().map(|s| (s - best).max(0.0)).sum::<f64>() / scores.len().max(1) as f64
    }
}

pub fn listener(lines: &[Line], index: usize) -> Option<usize> {
    let speaker = lines[index].speaker;
    let mut others = lines[index.saturating_sub(4)..(index + 4).min(lines.len())].iter().map(|l| l.speaker).filter(|&s| s != speaker);
    let one = others.next()?;
    others.all(|s| s == one).then_some(one)
}

pub fn said_before(lines: &[Line], index: usize) -> Option<&Line> {
    let ending = |t: &str| t.trim_end().chars().rev().take_while(|c| !c.is_alphanumeric()).any(|c| matches!(c, '?' | '？'));
    let line = &lines[index];
    let text = normalized(&line.text);
    let letters = text.chars().filter(|c| *c != ' ').count();
    if letters == 0 || !brief(&line.text) {
        return None;
    }
    let before = lines[..index].iter().enumerate().rev();
    before
        .filter(|(i, l)| l.speaker == line.speaker && listener(lines, *i) == listener(lines, index))
        .map(|(_, l)| l)
        .find(|l| l.translated && ending(&l.text) == ending(&line.text) && normalized(&l.text) == text)
}

pub fn merge_short(lines: Vec<Line>) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for line in lines {
        if let Some(prev) = out.last_mut() {
            let close = line.start - prev.end <= MERGE_GAP;
            let short = prev.seconds() < SHORT_LINE || line.seconds() < SHORT_LINE;
            let unfinished = line.start - prev.end <= THOUGHT_GAP && !ends_sentence(&prev.text) && goes_on(&line.text);
            let same = prev.speaker == line.speaker;
            if (broken(prev, &line) || (same && (unfinished || (close && short)))) && line.end - prev.start <= MAX_LINE {
                if line.seconds() > prev.seconds() {
                    prev.speaker = line.speaker;
                }
                prev.end = line.end;
                prev.text = scripts::joined([prev.text.as_str(), &line.text]);
                continue;
            }
        }
        out.push(line);
    }
    out
}

pub fn compact_speakers(lines: &mut [Line]) -> usize {
    let mut order: Vec<usize> = Vec::new();
    for l in lines.iter_mut() {
        let index = order.iter().position(|&s| s == l.speaker).unwrap_or_else(|| {
            order.push(l.speaker);
            order.len() - 1
        });
        l.speaker = index;
    }
    order.len()
}

fn broken(prev: &Line, line: &Line) -> bool {
    let continues = line.text.chars().find(|c| c.is_alphabetic()).is_some_and(char::is_lowercase);
    let fragment = word_count(&prev.text).min(word_count(&line.text)) <= FRAGMENT_WORDS;
    continues && fragment && !ends_sentence(&prev.text) && line.start - prev.end <= BROKEN_GAP
}

fn word_count(text: &str) -> usize {
    let plain = normalized(text);
    if plain.chars().any(scripts::unspaced) { plain.chars().filter(|c| *c != ' ').count().div_ceil(2) } else { plain.split_whitespace().count() }
}

pub fn brief(text: &str) -> bool {
    word_count(text) <= BRIEF_WORDS
}

pub fn padded(option: &str, original: &str) -> bool {
    let sentences = |t: &str| t.split_whitespace().filter(|w| ends_sentence(w)).count().max(1);
    scripts::latin(original) && sentences(option) > sentences(original)
}

pub fn wanted_words(line: &Line, text: &str, rate: f64) -> Option<usize> {
    let spoken = line.voiced();
    let seconds = estimate_seconds(text, rate);
    if !scripts::latin(&line.text) || word_count(&line.text) < FULL_WORDS || seconds >= spoken * EARLY {
        return None;
    }
    let now = word_count(text);
    let more = (spoken / seconds).min(1.45) - 1.0;
    Some(((now as f64 * (1.0 + more * 0.8)).round() as usize).max(now + 1))
}

pub fn fuller(options: Vec<String>, line: &Line, text: &str, rate: f64) -> Vec<String> {
    let spoken = line.voiced();
    let seconds = |t: &str| estimate_seconds(t, rate);
    let least = seconds(text) * WORTH_MORE;
    let mut out: Vec<String> = options.into_iter().filter(|o| (least..=spoken * FULLEST).contains(&seconds(o)) && !padded(o, text)).collect();
    out.sort_by(|a, b| seconds(b).total_cmp(&seconds(a)));
    out
}

pub fn numbered_lines(reply: &str) -> Vec<String> {
    let text = |l: &str| l.trim().trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches(['.', ')']).trim().to_string();
    reply.lines().map(text).filter(|l| !l.is_empty()).collect()
}

fn stems(text: &str) -> HashSet<String> {
    normalized(text).split(' ').filter(|w| w.chars().count() >= STEM).map(|w| w.chars().take(STEM).collect()).collect()
}

pub fn same_ideas(original: &str, short: &str, full: &str) -> bool {
    let (said, short, full) = (stems(original), stems(short), stems(full));
    let added = full.iter().filter(|w| !said.contains(*w) && !short.contains(*w)).count();
    let lost = said.iter().filter(|w| short.contains(*w) && !full.contains(*w)).count();
    added + lost <= (word_count(original) / 2).max(1)
}

pub fn natural_chars(text: &str, target: &str) -> Option<usize> {
    scripts::latin(text).then(|| (syllables(text) as f64 * 1.5 * chars_per_syllable(target)) as usize)
}

fn gender(pitch: Option<f32>) -> Option<(&'static str, &'static str)> {
    match pitch? {
        p if p >= HIGH_VOICE => Some(("a woman or a girl", "feminine")),
        p if p <= LOW_VOICE => Some(("a man", "masculine")),
        _ => None,
    }
}

pub fn who_talks(number: usize, speaker: Option<f32>, listener: Option<f32>, target: &str) -> String {
    let every = |word, forms| format!("every {target} word about \"{word}\" is {forms}");
    match (gender(speaker), gender(listener)) {
        (Some((me, mine)), Some((you, yours))) => {
            format!(" Speaker {number} is {me} and talks to {you}: {}, {}.", every("I", mine), every("you", yours))
        }
        (Some((me, mine)), None) => format!(" Speaker {number} is {me}: {}.", every("I", mine)),
        (None, Some((you, yours))) => format!(" Speaker {number} talks to {you}: {}.", every("you", yours)),
        (None, None) => String::new(),
    }
}

pub fn room_after(lines: &[Line], index: usize, total: f64) -> f64 {
    let end = lines[index].end;
    let next = lines[index + 1..].iter().map(|l| l.start).find(|&s| s >= end - 0.2).unwrap_or(total);
    (next - end - LINE_SPACING).clamp(0.0, MAX_OVERRUN)
}

pub fn syllables(text: &str) -> usize {
    let mut count = 0;
    let mut in_vowel = false;
    for c in text.to_lowercase().chars() {
        if c.is_ascii_digit() {
            count += 2;
            in_vowel = false;
            continue;
        }
        let vowel = "aeiouyàáâãäåæèéêëìíîïòóôõöœøùúûüýÿ".contains(c);
        if vowel && !in_vowel {
            count += 1;
        }
        in_vowel = vowel;
    }
    count.max(1)
}

pub fn default_rate(target: &str) -> f64 {
    match target {
        "it" => 6.0,
        "es" => 6.4,
        "fr" => 6.0,
        "pt" => 5.8,
        "de" => 5.2,
        _ => 4.8,
    }
}

pub fn chars_per_syllable(target: &str) -> f64 {
    match target {
        "it" => 2.7,
        "es" => 2.8,
        "pt" => 2.9,
        "fr" => 3.6,
        "de" => 3.7,
        _ => 3.9,
    }
}

pub fn estimate_seconds(text: &str, rate: f64) -> f64 {
    let pauses = text.trim_end_matches(['.', '!', '?', '…']).matches([',', ';', ':', '.', '!', '?', '…']).count();
    syllables(text) as f64 / rate.max(1.0) + pauses as f64 * 0.12
}

pub fn measured_rate(text: &str, seconds: f64) -> f64 {
    let pauses = estimate_seconds(text, f64::MAX);
    syllables(text) as f64 / (seconds - pauses).max(0.1)
}

pub fn shortest_seconds(text: &str) -> f64 {
    (syllables(text) as f64 / FASTEST_SPEECH).max(0.15)
}

pub fn updated_rate(old: f64, text: &str, seconds: f64) -> f64 {
    let count = syllables(text);
    if count < 5 || seconds < shortest_seconds(text) {
        return old;
    }
    let measured = (count as f64 / seconds).clamp(old * 0.6, old * 1.6);
    (old * 0.8 + measured * 0.2).clamp(3.0, 9.0)
}

pub fn misfit(seconds: f64, slot: f64, room: f64) -> f64 {
    if seconds > slot + room {
        (seconds - slot - room) / slot * 1.4 + room / slot * 0.3
    } else if seconds > slot {
        (seconds - slot) / slot * 0.3
    } else if seconds > slot * 0.55 {
        (slot - seconds) / slot * 0.5
    } else {
        (slot - seconds) / slot
    }
}

pub fn best_option(options: &[String], slot: f64, room: f64, rate: f64) -> Option<usize> {
    let cost = |i: usize| misfit(estimate_seconds(&options[i], rate), slot, room) + i as f64 * 0.02;
    (0..options.len()).min_by(|&a, &b| cost(a).total_cmp(&cost(b)))
}

pub fn choose(options: &[String], original: &str, slot: f64, room: f64, rate: f64) -> Option<usize> {
    let natural = options.first().is_some_and(|o| brief(original) && estimate_seconds(o, rate) <= slot);
    if natural { Some(0) } else { best_option(options, slot, room, rate) }
}

pub fn acceptable(line: &Line, seconds: f64, room: f64) -> bool {
    let slot = line.seconds();
    let spoken = if line.phrases.is_empty() { slot } else { line.phrases.iter().map(|p| p.1 - p.0).sum() };
    fits(seconds, slot, room) || (seconds <= slot && (brief(&line.text) || seconds >= spoken * MOSTLY_SPOKEN))
}

pub fn tempo_for(seconds: f64, slot: f64, room: f64) -> f64 {
    (seconds / (slot + room)).clamp(1.0, MAX_TEMPO)
}

pub fn fits(seconds: f64, slot: f64, room: f64) -> bool {
    seconds / (slot + room) <= GOOD_TEMPO && (seconds / slot >= TOO_SHORT || slot < SHORT_LINE)
}

pub fn language_name(code: &str) -> &'static str {
    match code {
        "it" => "Italian",
        "en" => "English",
        "es" => "Spanish",
        "fr" => "French",
        "de" => "German",
        "pt" => "Portuguese",
        "zh-CN" => "Simplified Chinese",
        "zh-TW" => "Traditional Chinese",
        "ja" => "Japanese",
        "ko" => "Korean",
        _ => "the target language",
    }
}

const COMMON_WORDS: [(&str, &str); 9] = [
    ("en", "the and you that is it of to i'm what have this for not we are don't my with was your be"),
    ("it", "che di non è il la per un una sono ho mi ti ma come questo con perché gli della hai cosa più"),
    ("es", "que de no el la es y los por qué una con lo está para pero como más yo te mi del muy"),
    ("fr", "que de je est pas le la vous les et un une il tu c'est ne pour dans ce qui des nous mais"),
    ("de", "ich die und der das ist nicht sie du es ein wir zu mit was auf eine den ja mich aber wie"),
    ("pt", "que não de o a é e eu um uma você para com os do da mas isso está em por muito se"),
    ("nl", "de het een en ik is niet dat van je wat we zijn maar op te met voor er heb hebben"),
    ("pl", "nie to się w na i że jest co jak tak do ja ale mnie za jestem mam czy z"),
    ("sv", "och att det är jag en som på inte du vi har för med av den till var ett kan"),
];

pub fn detect_language(text: &str) -> Option<&'static str> {
    if let Some(code) = scripts::from_script(text) {
        return Some(code);
    }
    let cyrillic = text.chars().filter(|c| ('а'..='я').contains(&c.to_ascii_lowercase()) || ('А'..='Я').contains(c)).count();
    if cyrillic * 2 > text.chars().filter(|c| c.is_alphabetic()).count() {
        return Some(if text.contains(['і', 'ї', 'є']) { "uk" } else { "ru" });
    }
    let lower = text.to_lowercase().replace('’', "'");
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphabetic() && c != '\'').filter(|w| !w.is_empty()).collect();
    let mut scores: Vec<(usize, &str)> = COMMON_WORDS
        .iter()
        .map(|(code, list)| {
            let list: Vec<&str> = list.split(' ').collect();
            (words.iter().filter(|w| list.contains(w)).count(), *code)
        })
        .collect();
    scores.sort_by(|a, b| b.0.cmp(&a.0));
    let enough = scores[0].0 >= 2 && scores[0].0 * 10 >= words.len() && scores[0].0 * 4 > scores[1].0 * 5;
    enough.then_some(scores[0].1)
}

pub fn could_be(text: &str, target: &str, source: &str) -> bool {
    let known = COMMON_WORDS.iter().any(|(code, _)| *code == source);
    let wrong = |code: &str| code != target && (!known || code == source);
    text.split_whitespace().count() < 4 || !detect_language(text).is_some_and(wrong)
}

pub fn voice_text(target: &str) -> Option<&'static str> {
    Some(match target {
        "it" => "Certo, oggi parliamo con calma di quello che è successo. Prima raccontami tutto dall'inizio, poi decidiamo insieme che cosa fare.",
        "en" => "Of course, today we can talk calmly about what happened. First tell me everything from the beginning, then we decide together what to do.",
        "es" => "Claro, hoy hablamos con calma de lo que ha pasado. Primero cuéntame todo desde el principio, luego decidimos juntos qué hacer.",
        "fr" => "Bien sûr, aujourd'hui on parle calmement de ce qui s'est passé. Raconte-moi d'abord tout depuis le début, puis on décide ensemble quoi faire.",
        "de" => "Natürlich, heute sprechen wir in Ruhe über das, was passiert ist. Erzähl mir zuerst alles von Anfang an, dann entscheiden wir zusammen, was wir tun.",
        "pt" => "Claro, hoje vamos falar com calma sobre o que aconteceu. Primeiro me conta tudo desde o início, depois decidimos juntos o que fazer.",
        _ => return None,
    })
}

pub fn iso639_2(code: &str) -> &str {
    match code {
        "it" => "ita",
        "en" => "eng",
        "es" => "spa",
        "fr" => "fra",
        "de" => "deu",
        "pt" => "por",
        "ja" => "jpn",
        "ko" => "kor",
        "zh" => "zho",
        "th" => "tha",
        "vi" => "vie",
        "id" => "ind",
        "ms" => "msa",
        "hi" => "hin",
        "tl" => "fil",
        "ar" => "ara",
        "fa" => "fas",
        "tr" => "tur",
        "" => "und",
        other => other,
    }
}

pub fn clean_option(line: &str) -> String {
    let mut t = line.trim().trim_start_matches(['-', '*', '•']).trim_start();
    let digits = t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits > 0 && digits <= 2 && t[digits..].starts_with(['.', ')', ':']) && t[digits + 1..].starts_with([' ', '"', '*']) {
        t = t[digits + 1..].trim_start();
    }
    let t = t.replace("**", "");
    let t = t.trim().trim_matches(['"', '“', '”', '«', '»']).trim();
    let mut out = String::with_capacity(t.len());
    let mut depth = 0usize;
    for c in t.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn parse_options(reply: &str, original: &str, count: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let source = normalized(original);
    let words = source.split(' ').count();
    for line in reply.lines() {
        let line = line.trim();
        let numbered = line.split_once(' ').filter(|(n, _)| count > 1 && n.parse::<usize>().is_ok_and(|n| (1..=count).contains(&n)));
        let option = clean_option(numbered.map_or(line, |(_, text)| text));
        let plain = normalized(&option);
        if plain.is_empty() || option.ends_with(':') || (plain == source && words > 2) {
            continue;
        }
        let dense = if scripts::latin(original) { 3 } else { 6 };
        if !scripts::latin(&option) || option.chars().count() > original.chars().count() * dense + 40 {
            continue;
        }
        if !out.iter().any(|o| normalized(o) == plain) {
            out.push(option);
        }
        if out.len() == count {
            break;
        }
    }
    out
}

pub fn normalized(text: &str) -> String {
    let flat: String = text
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    flat.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn similarity(a: &str, b: &str) -> f64 {
    let a: Vec<char> = normalized(a).chars().filter(|c| *c != ' ').collect();
    let b: Vec<char> = normalized(b).chars().filter(|c| *c != ' ').collect();
    let longest = a.len().max(b.len());
    if longest == 0 {
        return 1.0;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = if ca == cb { diagonal } else { diagonal + 1 };
            diagonal = row[j + 1];
            row[j + 1] = cost.min(row[j] + 1).min(diagonal + 1);
        }
    }
    1.0 - row[b.len()] as f64 / longest as f64
}

pub fn srt(entries: &[(f64, f64, &str)]) -> String {
    let stamp = |s: f64| {
        let ms = (s.max(0.0) * 1000.0).round() as u64;
        format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
    };
    entries
        .iter()
        .filter(|e| !e.2.trim().is_empty())
        .enumerate()
        .map(|(i, (start, end, text))| format!("{}\n{} --> {}\n{}\n\n", i + 1, stamp(*start), stamp(*end), text.trim()))
        .collect()
}

pub fn safe_file_name(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c })
        .collect();
    let joined = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = joined.chars().take(80).collect();
    let short = short.trim_matches([' ', '.']).to_string();
    if short.is_empty() {
        "Video".to_string()
    } else {
        short
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn w(start: f64, end: f64, text: &str) -> Word {
        Word { start, end, text: text.into() }
    }

    #[test]
    fn a_line_is_redone_only_when_this_voice_can_do_better() {
        let take = |likeness| Take { likeness: Some(likeness), clarity: Some(1.0), ..Default::default() };
        let line = |speaker, likeness| Line { speaker, takes: vec![take(likeness)], ..Default::default() };
        let mut lines: Vec<Line> = (0..10).map(|i| line(0, 0.2 + 0.02 * i as f64)).collect();
        lines.extend((0..10).map(|_| line(1, 0.6)));
        let chances = Chances::new(&lines);
        assert!(chances.gain(&lines[0]) > 0.05 && chances.gain(&lines[9]) < 0.001);
        assert!(chances.gain(&lines[0]) > chances.gain(&lines[5]));
        assert!(chances.gain(&line(2, 0.3)) > 0.1);
        assert_eq!(chances.gain(&Line::default()), f64::MAX);
    }

    #[test]
    fn a_short_line_said_again_keeps_its_translation() {
        let line = |speaker, text: &str| Line { speaker, text: text.into(), translated: true, ..Default::default() };
        let lines = [
            line(0, "Thank you."),
            line(1, "Come on?"),
            line(0, "Thank you!"),
            line(1, "Thank you."),
            line(1, "Come on!"),
            line(0, "I don't know what you mean."),
            line(0, "I don't know what you mean."),
        ];
        assert_eq!(said_before(&lines, 2), Some(&lines[0]));
        assert!([0, 3, 4, 6].iter().all(|&i| said_before(&lines, i).is_none()));
        let mut talk: Vec<Line> = (0..12).map(|i| line(if i % 2 == 0 { 0 } else { 1 + i / 6 }, "Something else entirely here.")).collect();
        talk[0].text = "Are you ready?".into();
        talk[2].text = "Are you ready?".into();
        talk[10].text = "Are you ready?".into();
        assert_eq!((listener(&talk, 0), listener(&talk, 10)), (Some(1), Some(2)));
        assert!(said_before(&talk, 2).is_some() && said_before(&talk, 10).is_none());
    }

    #[test]
    fn a_cut_off_line_is_noticed() {
        assert!(shortest_seconds("Mi hai rotto il cuore.") > 0.6);
        assert_eq!(shortest_seconds("Dai."), 0.15);
        assert_eq!(updated_rate(6.0, "Mi hai rotto il cuore.", 0.4), 6.0);
    }

    #[test]
    fn joins_tokens_into_timed_words() {
        let r = json!({
            "tokens": [" A", "sk", " not", ",", " you", "."],
            "timestamps": [0.0, 0.24, 0.4, 0.6, 0.8, 1.0],
            "durations": [0.24, 0.16, 0.2, 0.1, 0.2, 0.1]
        });
        let words = words_from_asr(&r, 10.0);
        assert_eq!(words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(), ["Ask", "not,", "you."]);
        assert!((words[0].start - 10.0).abs() < 1e-9 && (words[0].end - 10.4).abs() < 1e-9);
    }

    #[test]
    fn lines_follow_sentences_and_pauses() {
        let words = [w(0.0, 0.5, "You're"), w(0.5, 1.8, "late."), w(1.9, 2.4, "I"), w(2.4, 3.0, "know"), w(6.0, 6.5, "Go"), w(6.5, 7.0, "now")];
        let lines = build_lines(&words, &Sound::new(&[], 0.02));
        assert_eq!(lines.iter().map(|l| (l.start, l.end, l.text.as_str())).collect::<Vec<_>>(), [
            (0.0, 1.8, "You're late."),
            (1.9, 3.0, "I know"),
            (6.0, 7.0, "Go now"),
        ]);
    }

    #[test]
    fn short_neighbours_of_one_speaker_become_one_line() {
        let line = |start, end, speaker, text: &str| Line { start, end, speaker, text: text.into(), ..Default::default() };
        let merged = merge_short(vec![line(0.0, 0.4, 0, "Fine."), line(0.6, 2.4, 0, "I'm scared."), line(2.5, 3.0, 1, "Me too."), line(5.0, 5.5, 1, "Go.")]);
        assert_eq!(merged.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["Fine. I'm scared.", "Me too.", "Go."]);
        assert_eq!(merged[0].end, 2.4);
    }

    #[test]
    fn a_sentence_cut_by_a_pause_becomes_one_line_again() {
        let line = |start, end, text: &str| Line { start, end, text: text.into(), ..Default::default() };
        let merged = merge_short(vec![line(0.0, 2.6, "この動物の"), line(3.4, 5.4, "羽毛は"), line(6.0, 8.0, "栗色です。"), line(8.9, 10.5, "そう")]);
        assert_eq!(merged.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["この動物の羽毛は栗色です。", "そう"]);
        assert_eq!(merge_short(vec![line(0.0, 2.0, "of the Phantom"), line(3.0, 5.0, "We are done")]).len(), 2);
    }

    #[test]
    fn a_converted_take_stays_only_when_it_is_closer_and_as_clear() {
        let take = |likeness: f64, clarity: f64| Take { likeness: Some(likeness), clarity: Some(clarity), ..Default::default() };
        let raw = take(0.5, 1.0);
        assert!(take(0.6, 0.95).improves(&raw));
        assert!(!take(0.53, 1.0).improves(&raw));
        assert!(!take(0.6, 0.8).improves(&raw));
    }

    #[test]
    fn a_take_at_the_wrong_pitch_loses_to_a_less_alike_one() {
        let take = |likeness, voice| Take { likeness: Some(likeness), clarity: Some(1.0), tone: tone_apart(Some(voice), Some(109.0)), ..Default::default() };
        assert!(take(0.7, 113.0).score() > take(0.8, 132.0).score());
        assert!(take(0.8, 114.0).score() > take(0.7, 109.0).score());
        assert_eq!(tone_apart(None, Some(109.0)), 0.0);
        assert!((tone_apart(Some(109.0), Some(218.0)) - WORST_TONE).abs() < 1e-9);
    }

    #[test]
    fn a_reply_in_another_language_is_noticed() {
        assert!(!could_be("The philosophers focused on the Bible and it was written in Latin.", "it", "en"));
        assert!(could_be("I filosofi si sono concentrati sulla Bibbia, che era scritta in latino.", "it", "en"));
        assert!(could_be("Ok, Tom.", "it", "en"));
        assert!(could_be("Le prime civiltà, le prime macchine, il primo viaggio nello spazio.", "it", "en"));
        assert!(!could_be("The philosophers focused on the Bible and it was written in Latin.", "it", "und"));
        assert!(crate::dub::tools::manifest().targets.iter().all(|t| voice_text(t).is_some_and(|v| could_be(v, t, "und"))));
    }

    #[test]
    fn endless_sentences_are_split() {
        let words: Vec<Word> = (0..60).map(|i| w(i as f64 * 0.5, i as f64 * 0.5 + 0.45, "word")).collect();
        let lines = build_lines(&words, &Sound::new(&[], 0.02));
        assert!(lines.len() >= 3);
        assert!(lines.iter().all(|l| l.seconds() <= MAX_LINE));
        assert_eq!(lines.iter().map(|l| l.text.split(' ').count()).sum::<usize>(), 60);
    }

    #[test]
    fn picks_the_translation_that_fits_the_time() {
        let options: Vec<String> = [
            "Davvero non so di che cosa tu stia parlando in questo preciso momento.",
            "Non so proprio di cosa stai parlando.",
            "Boh.",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(best_option(&options, 2.4, 0.0, 6.0), Some(1));
        assert_eq!(best_option(&options, 4.8, 0.3, 6.0), Some(0));
        assert_eq!(best_option(&[], 2.0, 0.0, 6.0), None);
    }

    #[test]
    fn a_short_line_is_not_filled_with_other_words() {
        let options: Vec<String> = ["Un drago?", "Un drago, dici?", "Ma è davvero un drago?"].iter().map(|s| s.to_string()).collect();
        assert_eq!(choose(&options, "A dragon?", 1.9, 0.5, 5.0), Some(0));
        assert_eq!(choose(&options, "Is that really a dragon over there?", 1.9, 0.5, 5.0), Some(2));
        let line = |text: &str, phrases: &[Span]| Line { start: 0.0, end: 4.0, text: text.into(), phrases: phrases.to_vec(), ..Default::default() };
        assert!(acceptable(&line("Thank you.", &[]), 0.8, 0.0) && !acceptable(&line("Thank you.", &[]), 5.0, 0.0));
        let search = "I'm searching for someone.";
        assert!(!acceptable(&line(search, &[]), 1.4, 0.0) && acceptable(&line(search, &[(0.0, 0.7), (2.7, 4.0)]), 1.4, 0.0));
        assert!(padded("È un drago? Dimmi.", "A dragon?") && !padded("È un drago?", "A dragon?"));
        assert!(!padded("Vieni. Subito.", "Come here. Now.") && !padded("Sì. Certo.", "はい"));
        assert!(brief("ありがとう") && !brief("この動物の羽毛は栗色です"));
        assert_eq!((natural_chars("A dragon?", "it"), natural_chars("はい", "it")), (Some(12), None));
    }

    #[test]
    fn the_translator_knows_how_a_voice_sounds() {
        assert_eq!(
            who_talks(1, Some(95.0), Some(205.0), "Italian"),
            " Speaker 1 is a man and talks to a woman or a girl: every Italian word about \"I\" is masculine, every Italian word about \"you\" is feminine."
        );
        assert_eq!(who_talks(2, Some(205.0), Some(150.0), "Italian"), " Speaker 2 is a woman or a girl: every Italian word about \"I\" is feminine.");
        assert!(who_talks(1, Some(150.0), None, "Italian").is_empty());
    }

    #[test]
    fn a_sentence_broken_by_a_pause_is_one_line() {
        let line = |start, end, speaker, text: &str| Line { start, end, speaker, text: text.into(), ..Default::default() };
        let merged = merge_short(vec![line(0.0, 0.7, 2, "I'm"), line(2.0, 3.3, 1, "searching for someone."), line(3.5, 5.0, 0, "Someone very dear.")]);
        assert_eq!(merged.len(), 2);
        assert_eq!((merged[0].speaker, merged[0].end, merged[0].text.as_str()), (1, 3.3, "I'm searching for someone."));
        assert_eq!(merge_short(vec![line(0.0, 0.7, 2, "I'm"), line(2.5, 3.3, 1, "searching for someone.")]).len(), 2);
        assert_eq!(merge_short(vec![line(0.0, 0.7, 0, "Why?"), line(1.0, 2.6, 1, "because.")]).len(), 2);
        assert_eq!(merge_short(vec![line(0.0, 2.0, 0, "この動物の"), line(2.5, 4.0, 1, "羽毛は")]).len(), 2);
    }

    #[test]
    fn only_long_lines_that_end_early_are_made_fuller() {
        let said = "In questo momento sto lavorando in una società di recupero crediti.";
        let short = "I'm currently working at a debt recovery company.";
        let line = Line { start: 0.0, end: 5.2, text: said.into(), phrases: vec![(0.0, 3.3), (3.5, 5.2)], ..Default::default() };
        assert!(wanted_words(&line, short, 5.2).is_some_and(|w| (10..=13).contains(&w)));
        assert_eq!(wanted_words(&Line { end: 3.0, phrases: Vec::new(), ..line.clone() }, short, 5.2), None);
        assert_eq!(wanted_words(&Line { text: "Ciao, come stai?".into(), ..line.clone() }, "Hi.", 5.2), None);
        let good = "At the moment I'm working for a company that deals with debt recovery.";
        let endless = format!("{good} And it is a very large company with many different offices in Italy.");
        assert_eq!(fuller(vec![short.into(), good.into(), endless], &line, short, 5.2), [good]);
        let rate = measured_rate("First, then the end.", 2.0);
        assert!((estimate_seconds("First, then the end.", rate) - 2.0).abs() < 1e-6);
        let take = |seconds| Take { seconds, missing: line.missing(seconds), ..Default::default() };
        assert!(take(4.5).score() > take(3.0).score() + 0.1);
    }

    #[test]
    fn a_fuller_line_may_not_bring_new_ideas() {
        let said = "The doctor thinks that the girl will wake up tomorrow.";
        let short = "The doctor thinks the girl will wake up tomorrow.";
        assert!(same_ideas(said, short, "The doctor believes that the girl will wake up tomorrow."));
        assert!(!same_ideas(said, short, "The doctor believes the girl will wake up early another morning."));
        assert_eq!(numbered_lines("1. Uno due\n\n2) Tre\nQuattro"), ["Uno due", "Tre", "Quattro"]);
    }

    #[test]
    fn tempo_stays_natural() {
        assert_eq!(tempo_for(2.0, 2.0, 0.0), 1.0);
        assert_eq!(tempo_for(2.3, 2.0, 0.5), 1.0);
        assert!((tempo_for(2.2, 2.0, 0.0) - 1.1).abs() < 1e-9);
        assert_eq!(tempo_for(9.0, 2.0, 0.0), MAX_TEMPO);
        assert_eq!(tempo_for(0.5, 2.0, 0.0), 1.0);
        assert!(!fits(3.0, 2.0, 0.2) && !fits(1.2, 2.0, 0.2));
        assert!(fits(2.3, 2.0, 0.2) && fits(1.8, 2.0, 0.2) && fits(0.5, 1.0, 0.2));
    }

    #[test]
    fn the_best_take_is_clear_first_then_alike_and_on_time() {
        let take = |clarity, likeness, drift| Take { clarity: Some(clarity), likeness: Some(likeness), drift, ..Default::default() };
        let line = Line { takes: vec![take(0.5, 0.9, 0.0), take(0.95, 0.3, 0.1), take(1.0, 0.6, 0.1), take(1.0, 0.6, 0.5)], ..Default::default() };
        assert_eq!(line.best(), Some(&line.takes[2]));
        assert_eq!(Line { start: 1.0, end: 2.0, ..Default::default() }.spans(), [(1.0, 2.0)]);
    }

    #[test]
    fn room_stops_before_the_next_line() {
        let line = |start, end| Line { start, end, ..Default::default() };
        let lines = [line(0.0, 2.0), line(2.4, 4.0), line(9.0, 10.0)];
        assert!((room_after(&lines, 0, 20.0) - 0.32).abs() < 1e-9);
        assert_eq!(room_after(&lines, 1, 20.0), MAX_OVERRUN);
        assert_eq!(room_after(&lines, 2, 10.0), 0.0);
    }

    #[test]
    fn model_replies_become_clean_options() {
        let reply = "Here are the versions:\n1. \"Non so di cosa parli.\"\n2) **Non ho idea** (informale)\n- Non so di cosa parli!\n3. What are you talking about, man?";
        assert_eq!(
            parse_options(reply, "What are you talking about, man?", 5),
            ["Non so di cosa parli.", "Non ho idea"]
        );
        assert_eq!(clean_option("3.5 milioni di euro"), "3.5 milioni di euro");
        assert_eq!(clean_option("20. Quanti?"), "Quanti?");
        assert_eq!(parse_options("Ok.", "Ok.", 1), ["Ok."]);
        assert_eq!(parse_options("1 Sei un cretino.\n2 Che cretino.\n30 persone?", "You're a jerk.", 3), ["Sei un cretino.", "Che cretino.", "30 persone?"]);
        assert_eq!(parse_options("La memoria.\nLa memoria.\n3 Il ricordo.", "Memory.", 3), ["La memoria.", "Il ricordo."]);
    }

    #[test]
    fn similarity_ignores_case_and_punctuation() {
        assert_eq!(similarity("Ciao, a tutti!", "ciao a tutti"), 1.0);
        assert!(similarity("Dobbiamo seguire le passioni", "Dobbiamo eseguire le passioni") > 0.9);
        assert!(similarity("Dobbiamo seguire le passioni", "bla") < 0.3);
    }

    #[test]
    fn hears_which_language_is_spoken() {
        assert_eq!(detect_language("You're a jerk, Tom. Look, Celia, we have to follow our passions."), Some("en"));
        assert_eq!(detect_language("Ascolta, dobbiamo seguire le nostre passioni perché non è un gioco, è la vita che hai scelto."), Some("it"));
        assert_eq!(detect_language("Não sei o que você quer, mas isso é muito difícil para mim."), Some("pt"));
        assert_eq!(detect_language("No sé qué quieres, pero esto es muy difícil para mí y los demás."), Some("es"));
        assert_eq!(detect_language("Я не знаю, что это такое."), Some("ru"));
        assert_eq!(detect_language("Celia!"), None);
    }

    #[test]
    fn subtitles_and_names() {
        assert_eq!(srt(&[(1.5, 3661.25, "Ciao"), (4.0, 5.0, " ")]), "1\n00:00:01,500 --> 01:01:01,250\nCiao\n\n");
        assert_eq!(safe_file_name("A/B: \"C\"?  "), "A B C");
        assert_eq!(safe_file_name("..."), "Video");
    }
}
