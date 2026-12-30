using System.Text.Json;
using System.Text.Json.Serialization;
using static Katydid.Strings;

namespace Katydid;

public sealed record DubJob(
    [property: JsonPropertyName("id")] string Id,
    [property: JsonPropertyName("source")] string Source,
    [property: JsonPropertyName("target")] string Target,
    [property: JsonPropertyName("quality")] string Quality,
    [property: JsonPropertyName("title")] string Title,
    [property: JsonPropertyName("state")] string State,
    [property: JsonPropertyName("stage")] string Stage,
    [property: JsonPropertyName("percent")] double Percent,
    [property: JsonPropertyName("error")] string? Error,
    [property: JsonPropertyName("detail")] string? Detail,
    [property: JsonPropertyName("speakers")] int Speakers,
    [property: JsonPropertyName("lines")] int Lines,
    [property: JsonPropertyName("output")] string? Output
)
{
    [JsonIgnore] public bool Active => State is "queued" or "running";
}

public sealed record DubList(
    [property: JsonPropertyName("jobs")] DubJob[] Jobs,
    [property: JsonPropertyName("targets")] string[] Targets,
    [property: JsonPropertyName("missing_bytes")] Dictionary<string, Dictionary<string, long>> MissingBytes
)
{
    public long Missing(string target, string quality) => MissingBytes.GetValueOrDefault(target)?.GetValueOrDefault(quality) ?? 0;
}

public static class Dubbing
{
    public static readonly string[] Targets = ["it", "en", "es", "fr", "de", "pt"];
    public static readonly string[] MediaExtensions = ["mp4", "mkv", "mov", "webm", "avi", "m4v", "ts", "mp3", "m4a", "wav", "flac", "ogg"];

    public static string DefaultFolder => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyVideos), "Katydid");

    public static DubList? Parse(string json) => JsonSerializer.Deserialize<DubList>(json);

    public static string? Source(string? typed)
    {
        var text = (typed ?? "").Trim().Trim('"').Trim();
        if (text.Length == 0) return null;
        if (Path.IsPathFullyQualified(text)) return File.Exists(text) ? text : null;
        if (!text.Contains("://") && text.Contains('.') && text.Contains('/') && !text.Contains(' ')) text = "https://" + text;
        return Uri.TryCreate(text, UriKind.Absolute, out var u) && u.Scheme is "http" or "https" && u.Host.Contains('.') ? text : null;
    }

    public static string TargetFor(string target)
    {
        var code = target.Split('-')[0];
        return Targets.Contains(code) ? code : "en";
    }

    public static string TargetName(string code) => code switch
    {
        "it" => L("意大利语"),
        "es" => L("西班牙语"),
        "fr" => L("法语"),
        "de" => L("德语"),
        "pt" => L("葡萄牙语"),
        _ => L("英语"),
    };

    public static string QualityName(string quality) => quality switch
    {
        "fast" => L("快速"),
        "cinema" => L("影院"),
        _ => L("均衡"),
    };

    public static string QualityHint(string quality) => quality switch
    {
        "fast" => L("每句只译一版，最快完成。"),
        "cinema" => L("人声和配乐分得最干净，每句最多配六遍音，留下最像原声的；最慢。"),
        _ => L("每句试几版译文、最多配三遍音，留下最像原声又合拍的。"),
    };

    public static string FormatHint(string format) => format == "mkv"
        ? L("画面和原声原样保留；iPhone 和 iPad 上要用 VLC 之类的播放器。")
        : L("iPhone、电视和大多数设备都能直接播放。少见的画面格式会先转换，保存会慢一些。");

    public static string StageName(string stage) => stage switch
    {
        "setup" => L("下载配音所需的组件"),
        "download" => L("下载视频"),
        "extract" => L("提取声音"),
        "separate" => L("分开人声和配乐"),
        "listen" => L("听写并区分说话人"),
        "translate" => L("翻译台词"),
        "voice" => L("用原来的嗓音配音"),
        "check" => L("检查配音"),
        "mix" => L("混音"),
        "export" => L("保存视频"),
        "done" => L("完成"),
        _ => L("排队中"),
    };

    public static string Problem(string? code) => code switch
    {
        "download_failed" => L("组件没下载完，检查网络后再试。"),
        "models_missing" => L("本地模型没能加载，请在设置里检查 Katydid 本地 AI。"),
        "unsupported_system" => L("这台电脑还不支持配音。"),
        "no_audio" => L("这个视频没有声音。"),
        "bad_media" => L("读不了这个文件。"),
        "link_login" => L("这个视频要登录才能看，Katydid 下载不了。"),
        "link_drm" => L("这个视频有版权保护，下载不了。"),
        "link_unsupported" => L("这个链接里没找到视频。"),
        "link_unavailable" => L("这个视频已删除、不公开，或在你的地区看不了。"),
        "link_failed" => L("视频没下载下来，过一会儿再试。"),
        "no_speech" => L("没听到有人说话。"),
        "same_language" => L("视频说的已经是这种语言。"),
        "separation_failed" => L("人声没能分离出来。"),
        "translation_failed" => L("台词没能翻译。"),
        "voice_failed" => L("配音没能生成。"),
        "mix_failed" => L("配音没能混进视频。"),
        "output_failed" => L("没能保存到这个文件夹，检查权限和剩余空间。"),
        _ => L("配音出错了，可以再试一次。"),
    };

    public static string Size(long bytes) => bytes >= 1_000_000_000 ? $"{(bytes / 1e9).ToString("0.0", Culture)} GB" : $"{Math.Max(1, bytes / 1_000_000)} MB";
}
