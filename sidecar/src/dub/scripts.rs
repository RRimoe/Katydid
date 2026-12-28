const PARAKEET: &str = "bg hr cs da nl en et fi fr de el hu it lv lt mt pl pt ro ru sk sl es sv uk";
const WIDE: &str = "ja ko zh yue th vi id ms hi tl ar fa tr mk";
const TIMED: &str = "ja ko zh yue";
const CLONED_WITH_TEXT: &str = "zh en ja ko de fr ru pt es it";
const CRIES: &str = "うわ うわあ わあ うお うおお きゃ きゃあ ぎゃ ぎゃあ ぐあ ぐああ ぐわ はあ ふう ひい ひえ へえ あはは うふふ えへへ 啊呀 哎呀 으아 으악 꺄악 하아 아악";
const SOUNDS: &str = "ah aha ahah oh oho ooh uh uhuh huh eh ehm hm hmh mhm mm mh argh arg agh ugh urgh grr brr sh psh psst pst pf pff pft tsk ow aw oof whoa ах ох эх ух хм мм";
const ALONE: &str = "あうおはひふわん아으하악꺄흐흑啊呃哈嘿呜嗯";

fn lists(list: &str, code: &str) -> bool {
    !code.is_empty() && list.split(' ').any(|c| c == code)
}

pub fn wide(code: &str) -> bool {
    lists(WIDE, code)
}

pub fn timed(code: &str) -> bool {
    lists(TIMED, code)
}

pub fn cloned_with_text(code: &str) -> bool {
    lists(CLONED_WITH_TEXT, code)
}

pub fn majority(heard: &[String]) -> Option<String> {
    let known: Vec<&str> = heard.iter().map(String::as_str).filter(|c| lists(PARAKEET, c) || wide(c)).collect();
    let votes = |code: &str| known.iter().filter(|k| **k == code).count();
    let top = known.iter().copied().max_by_key(|c| (votes(c), !wide(c), std::cmp::Reverse(*c)))?;
    let (asian, all) = (known.iter().filter(|c| wide(c)).count(), known.len());
    if wide(top) && asian * 2 <= all {
        let europe = known.iter().copied().filter(|c| !wide(c));
        return europe.max_by_key(|c| (votes(c), std::cmp::Reverse(*c))).map(str::to_string);
    }
    Some(top.to_string())
}

pub fn unspaced(c: char) -> bool {
    matches!(c, '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}')
}

pub fn joined<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for part in parts.into_iter().map(str::trim).filter(|p| !p.is_empty()) {
        let tight = out.chars().last().is_some_and(unspaced) || part.chars().next().is_some_and(unspaced);
        if !out.is_empty() && !tight {
            out.push(' ');
        }
        out.push_str(part);
    }
    out
}

pub fn latin(text: &str) -> bool {
    text.chars().filter(|c| c.is_alphabetic()).all(|c| matches!(c, '\u{0}'..='\u{24f}' | '\u{1e00}'..='\u{1eff}'))
}

pub fn from_script(text: &str) -> Option<&'static str> {
    let letters: Vec<char> = text.chars().filter(|c| c.is_alphabetic()).collect();
    let count = |from: char, to: char| letters.iter().filter(|c| (from..=to).contains(*c)).count();
    let (kana, han, hangul) = (count('\u{3040}', '\u{30ff}'), count('\u{4e00}', '\u{9fff}'), count('\u{ac00}', '\u{d7a3}'));
    let most = |n: usize| n * 2 > letters.len();
    match () {
        _ if most(kana + han) && kana * 10 > han => Some("ja"),
        _ if most(han) => Some("zh"),
        _ if most(hangul) => Some("ko"),
        _ if most(count('\u{e00}', '\u{e7f}')) => Some("th"),
        _ if most(count('\u{900}', '\u{97f}')) => Some("hi"),
        _ => None,
    }
}

fn sound(token: &str) -> bool {
    let mut letters: Vec<char> = token.chars().collect();
    let long = letters.len() > 1;
    letters.dedup();
    let short: String = letters.iter().collect();
    let listed = SOUNDS.split(' ').any(|s| {
        let mut plain: Vec<char> = s.chars().collect();
        plain.dedup();
        plain.iter().collect::<String>() == short
    });
    let breath = |c: char| "hх".contains(c);
    let vowels: Vec<char> = letters.iter().copied().filter(|c| !breath(*c)).collect();
    let same = vowels.windows(2).all(|w| w[0] == w[1]) && vowels.first().is_some_and(|v| "aeiouаеио".contains(*v));
    let laugh = same && letters.iter().filter(|c| breath(**c)).count() >= 2;
    long && (listed || laugh)
}

fn only_sounds(text: &str) -> bool {
    let lower = text.to_lowercase();
    let tokens: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()).collect();
    let laugh = tokens.len() > 1 && tokens.iter().all(|t| matches!(*t, "ha" | "he" | "ха" | "хе"));
    !tokens.is_empty() && (laugh || tokens.into_iter().all(sound))
}

pub fn wordless(text: &str) -> bool {
    if only_sounds(text) {
        return true;
    }
    let sounds: String = text
        .chars()
        .map(|c| if ('ァ'..='ヶ').contains(&c) { char::from_u32(c as u32 - 0x60).unwrap_or(c) } else { c })
        .filter(|c| c.is_alphanumeric() && !"ーぁぃぅぇぉっ".contains(*c))
        .collect();
    let mut kinds: Vec<char> = sounds.chars().collect();
    kinds.dedup();
    kinds.is_empty() || lists(CRIES, &sounds) || (kinds.len() == 1 && ALONE.contains(kinds[0]))
}

pub fn believable(text: &str, rough: &str, seconds: f64) -> bool {
    let kana = |t: &str| t.chars().any(|c| ('ぁ'..='ヺ').contains(&c));
    let far = (matches!(from_script(text), Some("th" | "hi")) && from_script(rough).is_some_and(timed)) || (kana(rough) && !kana(text));
    let letters = |t: &str| t.chars().filter(|c| c.is_alphanumeric()).count();
    let dense = text.chars().filter(|c| unspaced(*c) || ('\u{ac00}'..='\u{d7a3}').contains(c)).count() * 2 > letters(text);
    let most = if dense { 14.0 } else { 28.0 };
    !far && letters(text) as f64 <= seconds * most + 6.0 && (rough.is_empty() || letters(text) <= letters(rough) * 3 + 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_is_the_one_heard_most() {
        let heard = |t: &str| majority(&t.split(' ').map(str::to_string).collect::<Vec<_>>());
        assert_eq!(heard("ja ja en ja zh nn").as_deref(), Some("ja"));
        assert_eq!(heard("en en ja ja").as_deref(), Some("en"));
        assert_eq!(heard("ja ja fr en de").as_deref(), Some("de"));
        assert_eq!(heard("nn km"), None);
        assert!(wide("ko") && !wide("it") && !wide("") && timed("yue") && !timed("th"));
    }

    #[test]
    fn asian_text_has_no_added_spaces() {
        assert_eq!(joined(["多", "く", "の", "OK", "です", "。"]), "多くのOKです。");
        assert_eq!(joined(["이제", "과학적", "데이터"]), "이제 과학적 데이터");
        assert_eq!(joined(["Fine.", "I'm", "scared."]), "Fine. I'm scared.");
    }

    #[test]
    fn scripts_are_told_apart() {
        assert_eq!(from_script("多くの場合、海外の"), Some("ja"));
        assert_eq!(from_script("按照原计划，他将在周二"), Some("zh"));
        assert_eq!(from_script("이제 과학적 데이터"), Some("ko"));
        assert_eq!(from_script("Perché no?"), None);
        assert!(latin("Perché l'œuvre è così? Ελλ".trim_end_matches("Ελλ")) && !latin("Ciao 先生"));
    }

    #[test]
    fn cries_are_not_words() {
        for cry in ["ああっ！", "うわーっ！", "アアア…", "あはは", "。", "하하하", "哈哈哈！"] {
            assert!(wordless(cry), "{cry}");
        }
        for word in ["はい", "いいえ", "うん。", "ええ", "おい！", "いい", "くそ！", "好", "네", "Go!"] {
            assert!(!wordless(word), "{word}");
        }
    }

    #[test]
    fn european_cries_are_not_words() {
        for cry in ["Ah!", "Ohhh...", "Aaah! Aah!", "Hmm.", "Mm-hmm.", "Ha ha ha!", "Hahaha", "Hehehe.", "Ugh.", "Shh!", "Uh-huh.", "Whoa!", "Ха-ха-ха!", "Ох."] {
            assert!(wordless(cry), "{cry}");
        }
        for word in ["Oh no!", "Hey!", "No.", "A", "He.", "I", "Mr.", "Um.", "TV", "Hi!", "Ho!", "Hi, hi!", "Ja.", "Ach so.", "Ha!", "Ah, bene.", "Go!", "3", "Ihr", "Ai"] {
            assert!(!wordless(word), "{word}");
        }
    }

    #[test]
    fn runaway_text_is_not_believed() {
        assert!(believable("掲示された見解は大雑把です。", "掲示された見解は大雑把", 3.0));
        assert!(!believable("กูโมะ", "羽毛は", 1.0) && believable("กูโมะ", "", 1.0));
        assert!(!believable("嗨。", "はい!", 1.0) && !believable(&"呜".repeat(200), "。", 4.0));
        assert!(!believable(&"ご視聴ありがとう".repeat(6), "", 1.5));
        assert!(!believable("ご視聴ありがとうございましたまた見てね", "は", 3.0));
    }
}
