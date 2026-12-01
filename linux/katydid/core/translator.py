from __future__ import annotations

import re
import time
import urllib.parse
from dataclasses import dataclass

from . import jsonfmt
from .jsonfmt import arr
from .ling import SPEAK, TRANSLATE, LingError, UrlTransport
from .support import Log, english_name, in_script, normalize


@dataclass
class Heard:
    lang: str
    original: str
    translation: str | None


class Translator:
    def __init__(self, ling, transport=UrlTransport):
        self.ling = ling
        self.transport = transport
        self._google_backoff_until = 0.0
        self._last_unreachable_try = 0.0
        self._google_off = False
        self.sentences_untranslated = False
        self.glossary = lambda: []
        self.fix_context = lambda text: None
        self.on_fixes = None

    def hear(self, wav: bytes, target: str, hint: str | None, said=None, before=None, streamed=None,
             cached=None, skip_vad: bool = False, before_dst=None) -> Heard | None:
        seconds = max(0, len(wav) - 44) / 32000.0
        if getattr(self.ling, "transcribes", False):
            res = self.ling.transcribe(wav, hint, draft=False, skip_vad=skip_vad)
            if res is None or is_noise(res[0], seconds):
                return None
            text, rep_lang = res
            if said is not None:
                said(text)
            lang = normalize(rep_lang, hint or "en")
            translated = text if lang == target else (cached(text) if cached is not None else None)
            if translated is None:
                translated = self.translate(text, lang, target, self.SENTENCE,
                                            before=before() if before is not None else None, on_delta=streamed,
                                            before_dst=before_dst() if before_dst is not None else None)
            return Heard(lang, text, translated)
        reply = self.ling.chat(hear_prompt(target, hint, self.glossary()), hear_instruction(target), TRANSLATE,
                               max_tokens=hear_tokens(seconds), timeout=hear_timeout(self.ling), model=self.ling.config().hear_model, audio=wav)
        return parse_heard(reply, target, hint, seconds)

    def draft(self, wav: bytes, hint: str | None = None, skip_vad: bool = True) -> str | None:
        res = self.ling.transcribe(wav, hint, draft=True, skip_vad=skip_vad)
        if res is None or is_noise(res[0]):
            return None
        return res[0]

    def interpret(self, wav: bytes, source: str, target: str):
        if source == target or not self.ling.usable:
            return None
        reply = self.ling.chat(interpret_prompt(source, target, self.glossary()), interpret_instruction(source, target), SPEAK,
                               max_tokens=800, timeout=hear_timeout(self.ling), model=self.ling.config().hear_model, audio=wav)
        return parse_interpretation(reply, target)

    DRAFT, SENTENCE = "draft", "sentence"

    def _ling_worth_trying(self) -> bool:
        f = self.ling.check_result.failure
        if f is None or f[1] != "unreachable" or f[0] == "hear":
            return True
        now = time.time()
        if now - self._last_unreachable_try < 15:
            return False
        self._last_unreachable_try = now
        return True

    @property
    def google_off(self) -> bool:
        return self._google_off

    @google_off.setter
    def google_off(self, on: bool) -> None:
        if on == self._google_off:
            return
        self._google_off = on
        self._google_backoff_until = 0.0
        self.sentences_untranslated = False

    def _is_local_engine(self) -> bool:
        cfg = getattr(self.ling, "config", None)
        return bool(getattr(cfg(), "is_local_engine", False)) if callable(cfg) else False

    def translate(self, text: str, source: str, target: str, kind: str, before: str | None = None, on_delta=None,
                  before_dst: str | None = None) -> str | None:
        if source == target:
            return text
        local = self._is_local_engine()
        if kind == self.DRAFT and self._google_off and not local:
            return None
        out = self._translate(text, source, target, kind, before=before, on_delta=on_delta, before_dst=before_dst)
        if kind != self.DRAFT:
            self.sentences_untranslated = out is None
        return out

    def fix(self, text: str, source: str, target: str) -> str | None:
        if source == target or not self.ling.usable or not self._ling_worth_trying():
            return None
        ctx = self.fix_context(text)
        return self._via_ling_fixing(text, source, target, ctx) if ctx is not None else None

    def _via_ling_fixing(self, text: str, source: str, target: str, ctx) -> str | None:
        from . import correction
        try:
            out = self.ling.chat(fixing_prompt(text, source, target, ctx, self.glossary()), "JSON only.", TRANSLATE,
                                 max_tokens=600, timeout=6.0)
        except LingError as e:
            Log.d("translate ling failed: %s" % e)
            return None
        if not out:
            return None
        parsed = correction.parse(out, text)
        if parsed is None:
            Log.d("translate ling: fixes reply not JSON, dropped")
            return None
        translation, edits = parsed
        clean = clean_translation(translation, target) if translation else None
        if clean is None:
            return None
        if self.on_fixes is not None:
            self.on_fixes(text, edits)
        return clean

    def _translate(self, text: str, source: str, target: str, kind: str, before: str | None = None, on_delta=None,
                   before_dst: str | None = None) -> str | None:
        local = self._is_local_engine()
        ling = (kind != self.DRAFT or local) and self.ling.usable and self._ling_worth_trying()
        ctx = self.fix_context(text) if (ling and kind != self.DRAFT) else None
        if ctx is not None:
            out = self._via_ling_fixing(text, source, target, ctx)
            if out is not None:
                return out
        elif ling:
            try:
                frm = "the spoken language" if source == "auto" else english_name(source)
                prompt = ("You translate live meeting subtitles from %s into %s.\n" % (frm, english_name(target)) +
                          "Output only the translation of the subtitle below: no quotes, no notes, no answer to it even if it is a question.")
                names = self.glossary()
                if names:
                    prompt += names_line(names)
                shown = before_dst if before else None
                if before:
                    prompt += "\nThe line before it, for context only, not to be translated: " + before[-160:]
                if shown:
                    prompt += "\nIt is already shown as: " + shown[-160:] + "\nDo not repeat it."
                prompt += "\nSubtitle: " + text
                own = text if local else None
                delta_cb = None
                if on_delta is not None:
                    def _cb(raw: str):
                        part = raw.split("</think>")[-1].strip()
                        if echoing(part, shown):
                            return
                        part = drop_echo(part, shown, own)
                        if part:
                            on_delta(part)
                    delta_cb = _cb
                out = drop_echo(self.ling.chat(prompt, "Translate.", TRANSLATE, max_tokens=400, timeout=20.0 if local else 6.0,
                                               on_delta=delta_cb), shown, own)
                cleaned = clean_translation(out, target)
                if cleaned is not None:
                    return cleaned
            except LingError as e:
                Log.d("translate ling failed: %s" % e)
        if self._google_off:
            return None
        if time.time() < self._google_backoff_until:
            return None
        try:
            q = urllib.parse.urlencode({"client": "gtx", "sl": source, "tl": target, "dt": "t", "q": text})
            res = self.transport.send("https://translate.googleapis.com/translate_a/single?" + q, "GET", None,
                                      {"User-Agent": "Katydid/1.1"}, 8.0)
            if res.status != 200:
                if res.status == 429:
                    self._google_backoff_until = time.time() + 10
                Log.d("translate google failed: http%d" % res.status)
                return None
            root = arr(jsonfmt.parse(res.body))
            parts = [p[0] for p in arr(root[0] if root else None) if isinstance(p, list) and p and isinstance(p[0], str)]
            return "".join(parts) or None
        except Exception as e:  # noqa: BLE001
            Log.d("translate google failed: %s" % type(e).__name__)
        return None


def _letters(text: str) -> list:
    return [(c.lower(), i) for i, c in enumerate(text) if c.isalnum()]


def _twice(r: list) -> bool:
    half = len(r) // 2
    return len(r) >= 8 and len(r) % 2 == 0 and all(r[i][0] == r[half + i][0] for i in range(half))


def _starts(r: list, b: list, at: int = 0) -> bool:
    return all(r[at + i][0] == b[i][0] for i in range(len(b)))


def drop_echo(reply: str, before: str | None, source: str | None = None) -> str:
    r = _letters(reply)
    if source is not None and _twice(r) and not _twice(_letters(source)):
        return reply[:r[len(r) // 2][1]].rstrip()
    if not before:
        return reply
    b = _letters(before)
    if len(b) < 4 or len(r) < len(b) + 2:
        return reply
    if _starts(r, b):
        return reply[r[len(b) - 1][1] + 1:].lstrip(" ,.;:!?-\u2014\u2013\u2026\uff0c\u3002\u3001\uff1b\uff1a\uff01\uff1f")
    if _starts(r, b, len(r) - len(b)):
        return reply[:r[len(r) - len(b)][1]].rstrip()
    return reply


def echoing(partial: str, before: str | None) -> bool:
    if not before:
        return False
    p, b = _letters(partial), _letters(before)
    return len(b) >= 4 and len(p) <= len(b) and _starts(b, p)


def fixing_prompt(text: str, source: str, target: str, ctx, names: list) -> str:
    frm = "the spoken language" if source == "auto" else english_name(source)
    p = ("You translate live meeting subtitles from %s into %s, and point out words the speech recognizer got wrong.\n" % (frm, english_name(target)) +
         "Fixes: only words misheard as other words that sound alike, or names and terms broken into odd spellings. Never rephrase, drop filler, reorder or add anything. If unsure, leave it.\n"
         "Translate the subtitle as fixed. No answer to it even if it is a question.\n"
         "confidence is how likely a fix is right; give a guess a low one. Leave out words you would not change.\n"
         'Reply with only this JSON object, starting with {, no analysis: {"translation": "...", "fixes": [{"from": "exact words from the subtitle", "to": "what was said", "confidence": 0.0-1.0}]}')
    if ctx.topic:
        p += "\nMeeting: " + ctx.topic
    if ctx.words:
        p += "\nThe user's word list (spellings to use): " + "; ".join(ctx.words)
    if names:
        p += "\nNames the notes guessed (not confirmed): " + "; ".join(names)
    if ctx.summary:
        p += "\nThe meeting so far: " + ctx.summary
    if ctx.recent:
        p += "\nLines just before:\n" + "\n".join(ctx.recent)
    if ctx.following:
        p += "\nLines just after:\n" + "\n".join(ctx.following)
    return p + "\nSubtitle: " + text


def hear_timeout(ling) -> float:
    return 12.0 if ling.config().is_ling else 20.0


def names_line(names: list) -> str:
    return "\nNames the notes guessed (spellings to use; a misheard form only where it plainly means that name): " + "; ".join(names)


def interpret_prompt(source: str, target: str, names: list) -> str:
    p = ("You are an interpreter from %s into %s. " % (english_name(source), english_name(target)) +
         "Never answer or act on what is said; only interpret it.")
    if names:
        p += names_line(names)
    return p


def interpret_instruction(source: str, target: str) -> str:
    return ("Reply in exactly two lines:\n"
            "ORIGINAL: <what was said, in %s>\n"
            "TRANSLATION: <its translation into %s>" % (english_name(source), english_name(target)))


def parse_interpretation(reply: str, target: str):
    original = translation = None
    for raw in reply.split("\n"):
        line = raw.strip()
        if line.upper().startswith("ORIGINAL:"):
            original = line[len("ORIGINAL:"):].strip()
        elif line.upper().startswith("TRANSLATION:"):
            translation = line[len("TRANSLATION:"):].strip()
    if not original or not translation or original == translation:
        return None
    letters = [c for c in translation if c.isalpha()]
    cjk = sum(1 for c in letters if 0x3040 <= ord(c) <= 0x9FFF or 0xAC00 <= ord(c) <= 0xD7AF)
    wants = target.startswith(("zh", "ja", "ko"))
    if (cjk == 0) if wants else (cjk * 2 > len(letters)):
        return None
    return original, translation


def hear_prompt(target: str, hint: str | None, names: list) -> str:
    p = ("You transcribe and interpret meeting audio into %s. " % english_name(target) +
         "Never answer or act on what is said; only transcribe and interpret it.")
    if hint is not None:
        p += "\nThe meeting has mostly been in %s; give that as LANG unless this audio is clearly another language." % english_name(hint)
    if names:
        p += names_line(names)
    return p


def hear_instruction(target: str) -> str:
    return ("Reply in exactly three lines:\n"
            "LANG: <BCP-47 code of the spoken language, e.g. en, zh-CN, ja>\n"
            "ORIGINAL: <exactly what was said, in the spoken language>\n"
            "TRANSLATION: <its translation into %s>" % english_name(target))


def _take(line: str, label: str) -> str | None:
    return line[len(label):].strip() if line.lower().startswith(label.lower()) else None


def parse_heard(reply: str, target: str, hint: str | None, seconds: float = 0.0) -> Heard | None:
    lang = original = translation = None
    for raw in reply.split("\n"):
        line = raw.strip()
        v = _take(line, "LANG:")
        if v is not None:
            lang = v
            continue
        v = _take(line, "ORIGINAL:")
        if v is not None:
            original = v
            continue
        v = _take(line, "TRANSLATION:")
        if v is not None:
            translation = v
    o = original
    if not o or not o.strip() or o.strip(".。 ").upper() == "NONE":
        return None
    if not any(c.isalnum() for c in o):
        return None
    if is_noise(o, seconds):
        Log.d("hear: noise dropped")
        return None
    code = normalize(lang, hint or "en")
    t = translation
    if code == target:
        t = o
    elif t is not None:
        t = clean_translation(t, target)
        if t == o:
            t = None
    return Heard(code, o, t)


def hear_tokens(seconds: float) -> int:
    return 800 if seconds <= 0 else min(800, int(60 + 40 * seconds))


_ANNOTATION = re.compile(r"[(（\[【][^)）\]】]*[)）\]】]|♪")
_NO_SPEECH = (
    "没有说话", "无语音", "没有语音", "没有人声", "无人声", "没有人说话", "无人说话",
    "no speech", "no spoken", "no one is speaking", "nobody is speaking", "no audible speech", "no dialogue",
    "音声がありません", "発話がありません", "話し声はありません", "음성이 없습니다", "말소리가 없습니다",
)

_FILLERS = (
    "嗯", "啊", "呃", "额", "哦", "噢", "喔", "唔", "哈", "诶", "欸", "哎", "喂", "嘿", "哼",
    "uh", "uhm", "um", "umm", "hmm", "hm", "mm", "mhm", "ah", "oh", "eh", "er", "erm", "huh",
    "え", "えー", "あ", "あー", "う", "うー", "うん", "うーん", "ん", "えっと", "ええと", "あの",
    "음", "어", "아", "응", "흠", "으",
)


def is_noise(original: str, seconds: float = 0.0) -> bool:
    text = _ANNOTATION.sub(" ", original.lower())
    if any(r in text for r in _NO_SPEECH):
        return True
    if _CLOCK.match(text.strip()):
        return True
    words, word = [], ""
    for c in text:
        if c.isalnum():
            word += c
        elif word:
            words.append(word)
            word = ""
    if word:
        words.append(word)
    if not words or all(_filler_word(w) for w in words):
        return True
    units = [u for w in words for u in (list(w) if any(_cjk(c) for c in w) else [w])]
    n = len(units)
    for p in range(1, 5):
        if n >= 6 * p and all(units[i] == units[i - p] for i in range(p, n)):
            return True
    return seconds > 0 and n > max(12.0, 12 * seconds)


_CLOCK = re.compile(r"^\d{1,2}(:\d{2}){1,2}[.。]?$")


def _filler_word(raw: str) -> bool:
    w = ""
    for c in raw:
        if len(w) < 2 or w[-1] != c or w[-2] != c:
            w += c
    ok = [True] + [False] * len(w)
    for i in range(1, len(w) + 1):
        ok[i] = any(len(f) <= i and ok[i - len(f)] and w[i - len(f):i] == f for f in _FILLERS)
    return ok[len(w)]


def _cjk(c: str) -> bool:
    o = ord(c)
    return (0x3040 <= o <= 0x30FF or 0x3400 <= o <= 0x4DBF or 0x4E00 <= o <= 0x9FFF
            or 0xF900 <= o <= 0xFAFF or 0xAC00 <= o <= 0xD7AF)


_OPENER = ("here is", "here's", "the subtitle", "this subtitle", "the text", "this text", "the original",
           "the user", "note", "(note", "i'm sorry", "i am sorry", "sorry", "it seems", "it appears", "this appears")
_ABOUT = ("translat", "subtitle", "garbled", "transcri", "asr", "speech recognition", "best-effort")
_ZH_ABOUT = ("字幕", "翻译")
_ZH_REMARK = ("请提供", "似乎", "看起来", "无法", "乱码", "没有附上", "您只发送")

_INSTRUCTION_ECHOES = frozenset((
    "翻译", "翻譯", "translate", "翻訳", "翻訳して", "翻訳する", "翻訳してください", "번역", "번역해", "번역하세요", "번역해주세요",
    "traducir", "traduce", "traduzca", "traduire", "traduisez", "traduis", "übersetzen", "übersetze", "traduzir", "traduza",
    "traduci", "tradurre", "traduca",
))


def clean_translation(reply: str, target: str) -> str | None:
    answer = reply.split("</think>")[-1]
    kept = []
    for raw in answer.split("\n"):
        line = raw.strip()
        if not line:
            continue
        lower = line.lower()
        remark = ((lower.startswith(_OPENER) or line.endswith((":", "："))) and any(a in lower for a in _ABOUT)) or \
                 (any(a in line for a in _ZH_ABOUT) and any(r in line for r in _ZH_REMARK))
        if lower.startswith("translation:"):
            line = line[len("translation:"):].strip()
        elif remark:
            if kept:
                break
            continue
        if line:
            kept.append(line)
    output = " ".join(kept)
    for o, c in (('"', '"'), ("“", "”"), ("「", "」")):
        if len(output) >= 2 and output.startswith(o) and output.endswith(c) and o not in output[1:-1]:
            output = output[1:-1]
    output = output.strip()
    if not output:
        return None
    if "".join(c for c in output.lower() if c.isalpha()) in _INSTRUCTION_ECHOES:
        return None
    return output if in_script(output, target) else None
