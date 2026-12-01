using System.Text;
using System.Text.RegularExpressions;

namespace Katydid;

public sealed class ClauseGate(string source, string target)
{
    readonly List<string> passed = [];
    string seen = "";
    int consumed;

    public bool Open { get; private set; } = true;
    public string? Why { get; private set; }
    public IReadOnlyList<string> Passed => passed;

    public List<string> Feed(string partial)
    {
        var ready = new List<string>();
        if (!Open) return ready;
        if (consumed == 0 && partial.TrimStart().StartsWith("<think>", StringComparison.Ordinal)) return ready;
        if (!partial.StartsWith(seen[..consumed], StringComparison.Ordinal)) { Close("the reply started over"); return ready; }
        if (Translator.Strays(partial, source, target)) { Close("another script in the reply"); return ready; }
        while (true)
        {
            var cut = SpeakEngine.NextClauseCut(partial, consumed);
            if (cut <= consumed) break;
            var piece = partial[consumed..cut].Trim();
            consumed = cut;
            if (piece.Length == 0) continue;
            if (Problem(piece) is { } why) { Close(why); break; }
            passed.Add(piece);
            ready.Add(piece);
        }
        seen = partial;
        return ready;
    }

    public string? Rest(string final)
    {
        if (passed.Count == 0) return final;
        var at = 0;
        foreach (var clause in passed)
        {
            var i = final.IndexOf(clause, at, StringComparison.Ordinal);
            if (i < 0 || final[at..i].Trim().Length > 0) return null;
            at = i + clause.Length;
        }
        return final[at..].Trim();
    }

    void Close(string why) { Open = false; Why = why; }

    string? Problem(string piece)
    {
        if (piece.IndexOfAny(['<', '>', '*', '#', '`', '[', ']', '{', '}']) >= 0) return "markup in the reply";
        if ("\"“”「『'‘(（".Contains(piece[0])) return "a quote or note in the reply";
        if (Introduces(piece)) return "a colon that may introduce the answer";
        if (Translator.CleanTranslation(piece, target) != piece) return "a remark, an echo or the wrong script";
        if (!OwnScript(piece, target)) return "not in the target's script";
        if (Echo(piece, source)) return "the source repeated";
        return null;
    }

    static bool Introduces(string piece)
    {
        for (int i = 0; i < piece.Length; i++)
            if (piece[i] is ':' or '：' && !(i > 0 && i + 1 < piece.Length && char.IsDigit(piece[i - 1]) && char.IsDigit(piece[i + 1])))
                return true;
        return false;
    }

    public static bool OwnScript(string text, string target)
    {
        Func<Rune, bool>? script = target.Split('-')[0] switch
        {
            "ru" or "uk" or "bg" or "sr" or "be" or "kk" or "mk" => (Rune r) => r.Value is >= 0x0400 and <= 0x052F,
            "ar" or "fa" or "ur" => (Rune r) => r.Value is >= 0x0600 and <= 0x08FF,
            "he" => (Rune r) => r.Value is >= 0x0590 and <= 0x05FF,
            "el" => (Rune r) => r.Value is >= 0x0370 and <= 0x03FF or >= 0x1F00 and <= 0x1FFF,
            "th" => (Rune r) => r.Value is >= 0x0E00 and <= 0x0E7F,
            "hi" or "mr" or "ne" => (Rune r) => r.Value is >= 0x0900 and <= 0x097F,
            _ => null,
        };
        int letters = 0, own = 0;
        foreach (var r in text.EnumerateRunes())
        {
            if (!Rune.IsLetter(r)) continue;
            letters++;
            if (script?.Invoke(r) == true) own++;
        }
        return script is null || letters == 0 || own * 2 > letters;
    }

    public static bool Echo(string piece, string source)
    {
        static string Letters(string s) => new(s.ToLowerInvariant().Where(char.IsLetterOrDigit).ToArray());
        var bare = Letters(piece);
        if (bare.Length >= 4 && Letters(source).Contains(bare, StringComparison.Ordinal)) return true;
        static string[] Words(string s) => Regex.Split(s.ToLowerInvariant(), @"[^\p{L}\p{N}]+").Where(w => w.Length > 0).ToArray();
        var words = Words(piece);
        if (words.Length == 0) return false;
        var from = Words(source).ToHashSet();
        return words.Count(from.Contains) * 2 > words.Length;
    }
}
