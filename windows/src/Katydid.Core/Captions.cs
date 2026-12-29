using System.Text.Json;
using System.Text.Json.Serialization;
using static Katydid.Strings;

namespace Katydid;

public sealed record CaptionLine(
    [property: JsonPropertyName("start")] double Start,
    [property: JsonPropertyName("end")] double End,
    [property: JsonPropertyName("text")] string Text,
    [property: JsonPropertyName("translation")] string Translation
)
{
    [JsonIgnore] public string Shown => Translation.Length > 0 ? Translation : Text;
}

public sealed record CaptionStatus(
    [property: JsonPropertyName("job")] DubJob? Job,
    [property: JsonPropertyName("seconds")] double Seconds,
    [property: JsonPropertyName("prepared")] double Prepared,
    [property: JsonPropertyName("ready")] bool Ready,
    [property: JsonPropertyName("wait")] double? Wait,
    [property: JsonPropertyName("missing_bytes")] long MissingBytes
)
{
    [JsonIgnore] public bool Working => Job?.Active == true;
    [JsonIgnore] public bool Followable => Seconds > 0 && Job is { State: "running" or "queued" or "done" };
}

public sealed record CaptionPoint(
    [property: JsonPropertyName("state")] string State,
    [property: JsonPropertyName("position")] double? Position,
    [property: JsonPropertyName("speed")] double Speed,
    [property: JsonPropertyName("prepared")] double Prepared,
    [property: JsonPropertyName("lines")] CaptionLine[] Lines
);

public enum CaptionShow { Nothing, Line, Waiting, Ready, Searching, NotYet }

public static class Captions
{
    public const double Early = 0.05, Linger = 0.5, Shortest = 1.2, CharsPerSecond = 17;
    public const double LostAfter = 4, FreshFor = 3;

    public static CaptionStatus? ParseStatus(string json) => JsonSerializer.Deserialize<CaptionStatus>(json);
    public static CaptionPoint? ParsePoint(string json) => JsonSerializer.Deserialize<CaptionPoint>(json);

    public static CaptionLine? Showing(IReadOnlyList<CaptionLine> lines, double at)
    {
        for (var i = lines.Count - 1; i >= 0; i--)
        {
            var line = lines[i];
            if (line.Start - Early > at) continue;
            var until = Math.Max(line.End + Linger, line.Start + Math.Max(Shortest, line.Shown.Length / CharsPerSecond));
            return at < until ? line : null;
        }
        return null;
    }

    public static double? Now(CaptionPoint? point, double since) => point?.Position is not { } at ? null
        : point.State == "following" ? at + point.Speed * Math.Min(since, FreshFor) : at;

    public static (CaptionShow Show, CaptionLine? Line) View(CaptionStatus? status, CaptionPoint? point, double since, bool followed, double lostFor)
    {
        if (Now(point, since) is { } at)
        {
            if (Showing(point!.Lines, at) is { } line) return (CaptionShow.Line, line);
            return (at > point.Prepared + Early && status?.Working == true ? CaptionShow.NotYet : CaptionShow.Nothing, null);
        }
        if (followed) return (lostFor >= LostAfter ? CaptionShow.Searching : CaptionShow.Nothing, null);
        return (status?.Ready == true ? CaptionShow.Ready : CaptionShow.Waiting, null);
    }

    public static string WaitText(double? seconds) => seconds switch
    {
        null => L("正在准备字幕…"),
        < 60 => L("正在准备字幕，不到一分钟就好…"),
        var s => LF("正在准备字幕，大约还要 %lld 分钟…", (long)Math.Ceiling(s.Value / 60)),
    };

    public static string StageName(DubJob job) => job.State == "queued" ? L("排队中") : job.Stage switch
    {
        "setup" => L("下载字幕所需的组件"),
        "download" => L("下载视频的声音"),
        "extract" => L("提取声音"),
        "listen" or "translate" => L("听写并翻译"),
        _ => L("排队中"),
    };

    public static string Problem(string? code) => code switch
    {
        "unsupported_system" => L("这台电脑还不支持从链接准备字幕。"),
        "language_unsupported" => L("这种语言还不能提前准备字幕，请用实时字幕。"),
        "download_failed" or "models_missing" or "no_audio" or "bad_media" or "link_login" or "link_drm" or "link_unsupported"
            or "link_unavailable" or "link_failed" or "no_speech" or "output_failed" => Dubbing.Problem(code),
        _ => L("字幕没能准备好，可以再试一次。"),
    };
}

public sealed class CaptionFeed(Func<byte[], Task<CaptionPoint?>> hear, Func<double> clock)
{
    public const int Batch = Segmenter.Rate / 4, Most = Segmenter.Rate * 9;
    readonly object gate = new();
    readonly List<short> waiting = [];
    double waitingUntil;
    bool sending;
    CaptionPoint? point;
    double pointAt;
    double? lostAt;

    public bool Followed { get; private set; }
    public CaptionPoint? Point { get { lock (gate) return point; } }
    public double Since { get { lock (gate) return clock() - pointAt; } }
    public double LostFor { get { lock (gate) return lostAt is { } at ? clock() - at : 0; } }

    public Task Hear(short[] samples)
    {
        lock (gate)
        {
            waiting.AddRange(samples);
            if (waiting.Count > Most) waiting.RemoveRange(0, waiting.Count - Most);
            waitingUntil = clock();
            if (sending || waiting.Count < Batch) return Task.CompletedTask;
            sending = true;
        }
        return Send();
    }

    async Task Send()
    {
        while (true)
        {
            byte[] pcm;
            double until;
            lock (gate)
            {
                if (waiting.Count < Batch) { sending = false; return; }
                pcm = new byte[waiting.Count * 2];
                Buffer.BlockCopy(waiting.ToArray(), 0, pcm, 0, pcm.Length);
                waiting.Clear();
                until = waitingUntil;
            }
            var got = await hear(pcm).ConfigureAwait(false);
            lock (gate)
            {
                if (got is null) continue;
                point = got; pointAt = until;
                if (got.Position is not null) { Followed = true; lostAt = null; }
                else lostAt ??= clock();
            }
        }
    }
}
