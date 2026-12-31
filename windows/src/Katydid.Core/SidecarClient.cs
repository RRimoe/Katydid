using System.Security.Cryptography;
using System.Diagnostics;
using System.Net.Http.Headers;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Katydid;

public sealed record SidecarHardware(
    [property: JsonPropertyName("os")] string Os,
    [property: JsonPropertyName("arch")] string Arch,
    [property: JsonPropertyName("cpu_cores")] int CpuCores,
    [property: JsonPropertyName("avx2")] bool Avx2,
    [property: JsonPropertyName("total_ram_mb")] long TotalRamMb,
    [property: JsonPropertyName("free_ram_mb")] long FreeRamMb,
    [property: JsonPropertyName("gpu_name")] string? GpuName,
    [property: JsonPropertyName("total_vram_mb")] long TotalVramMb,
    [property: JsonPropertyName("free_vram_mb")] long FreeVramMb,
    [property: JsonPropertyName("accelerator")] string Accelerator,
    [property: JsonPropertyName("recommended_profile")] string RecommendedProfile
);

public sealed record SidecarProfile(
    [property: JsonPropertyName("id")] string Id,
    [property: JsonPropertyName("name")] string Name,
    [property: JsonPropertyName("name_en")] string NameEn,
    [property: JsonPropertyName("hardware_hint")] string HardwareHint,
    [property: JsonPropertyName("hardware_hint_en")] string HardwareHintEn,
    [property: JsonPropertyName("description")] string Description,
    [property: JsonPropertyName("description_en")] string DescriptionEn,
    [property: JsonPropertyName("stt_model")] string SttModel,
    [property: JsonPropertyName("llm_model")] string LlmModel,
    [property: JsonPropertyName("tts_model")] string? TtsModel,
    [property: JsonPropertyName("estimated_ram_mb")] long EstimatedRamMb,
    [property: JsonPropertyName("installed")] bool Installed,
    [property: JsonPropertyName("recommended")] bool Recommended,
    [property: JsonPropertyName("selected")] bool Selected,
    [property: JsonPropertyName("loaded")] bool Loaded
);

public sealed record SidecarDownload(
    [property: JsonPropertyName("stage")] string Stage,
    [property: JsonPropertyName("profile_id")] string? ProfileId,
    [property: JsonPropertyName("current_item")] string? CurrentItem,
    [property: JsonPropertyName("item_index")] int ItemIndex,
    [property: JsonPropertyName("item_count")] int ItemCount,
    [property: JsonPropertyName("bytes_done")] long BytesDone,
    [property: JsonPropertyName("bytes_total")] long BytesTotal,
    [property: JsonPropertyName("percent")] double Percent,
    [property: JsonPropertyName("speed_bps")] long SpeedBps,
    [property: JsonPropertyName("error")] string? Error
);

public sealed record SidecarGuard(
    [property: JsonPropertyName("requested_profile")] string RequestedProfile,
    [property: JsonPropertyName("effective_profile")] string EffectiveProfile,
    [property: JsonPropertyName("downgraded")] bool Downgraded,
    [property: JsonPropertyName("reason")] string? Reason,
    [property: JsonPropertyName("free_ram_mb")] long FreeRamMb,
    [property: JsonPropertyName("free_vram_mb")] long FreeVramMb
);

public sealed record SidecarStatus(
    [property: JsonPropertyName("service")] string Service,
    [property: JsonPropertyName("version")] string Version,
    [property: JsonPropertyName("manifest_version")] string ManifestVersion,
    [property: JsonPropertyName("manifest_source")] string ManifestSource,
    [property: JsonPropertyName("hardware")] SidecarHardware Hardware,
    [property: JsonPropertyName("selected_profile")] string SelectedProfile,
    [property: JsonPropertyName("loaded_profile")] string? LoadedProfile,
    [property: JsonPropertyName("loaded_tts")] string? LoadedTts,
    [property: JsonPropertyName("tts_ready")] bool TtsReady,
    [property: JsonPropertyName("workers_running")] bool WorkersRunning,
    [property: JsonPropertyName("anti_swap")] SidecarGuard? AntiSwap,
    [property: JsonPropertyName("download")] SidecarDownload Download,
    [property: JsonPropertyName("profiles")] SidecarProfile[] Profiles
);

public sealed class SidecarClient
{
    public const int DefaultPort = 18765;

    public static string BaseUrl(int port = DefaultPort) =>
        $"http://127.0.0.1:{(port > 0 ? port : DefaultPort)}/v1/";

    public static (string SttModel, string LlmModel) ProfileModels(string? profile) => profile switch
    {
        "light" => ("parakeet-tdt-0.6b-v3", "gemma-4-e2b-q4_k_m"),
        "high" => ("whisper-large-v3-turbo-q8_0", "qwen3.5-9b-q4_k_m"),
        _ => ("whisper-large-v3-turbo-q5_0", "qwen3.5-4b-q4_k_m"),
    };

    public static string DataDir
    {
        get
        {
            var env = Environment.GetEnvironmentVariable("KATYDID_DATA_DIR");
            if (!string.IsNullOrEmpty(env)) return env;
            if (OperatingSystem.IsWindows())
                return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "Katydid", "sidecar");
            var home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            if (OperatingSystem.IsMacOS()) return Path.Combine(home, "Library", "Application Support", "Katydid", "sidecar");
            var xdg = Environment.GetEnvironmentVariable("XDG_DATA_HOME");
            return Path.Combine(string.IsNullOrEmpty(xdg) ? Path.Combine(home, ".local", "share") : xdg, "katydid", "sidecar");
        }
    }

    public static string TokenPath => Path.Combine(DataDir, "sidecar.token");

    public static string? Token()
    {
        try
        {
            var t = File.ReadAllText(TokenPath).Trim();
            return t.Length > 0 ? t : null;
        }
        catch { return null; }
    }

    static HttpRequestMessage Request(HttpMethod method, string url, string? json = null)
    {
        var req = new HttpRequestMessage(method, url);
        if (json is not null) req.Content = new StringContent(json, Encoding.UTF8, "application/json");
        if (Token() is { } t) req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", t);
        return req;
    }

    readonly HttpClient http;
    readonly int port;
    static readonly SemaphoreSlim launching = new(1, 1);
    Process? spawned;
    bool renewed;

    public string? AppVersion { get; init; }
    public Func<Stream?>? Bundled { get; init; }

    public SidecarStatus? Status { get; private set; }
    public bool Running { get; private set; }
    public string? LastError { get; private set; }
    public event Action? Changed;

    public SidecarClient(int port = DefaultPort, HttpMessageHandler? handler = null)
    {
        this.port = port > 0 ? port : DefaultPort;
        http = handler is null ? new HttpClient(new HttpClientHandler { UseProxy = false }) : new HttpClient(handler);
        http.Timeout = TimeSpan.FromSeconds(180);
    }

    string Endpoint(string path) => $"http://127.0.0.1:{port}{path}";

    public async Task<bool> PingAsync(CancellationToken ct = default)
    {
        try
        {
            using var cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
            cts.CancelAfter(TimeSpan.FromSeconds(2));
            using var resp = await http.GetAsync(Endpoint("/v1/katydid/health"), cts.Token);
            Running = resp.IsSuccessStatusCode;
            return Running;
        }
        catch
        {
            Running = false;
            return false;
        }
    }

    static string BinaryName => OperatingSystem.IsWindows() ? "katydid-sidecar.exe" : "katydid-sidecar";
    static string DefaultBinary => Path.Combine(Paths.Root, BinaryName);

    public static string? FindBinary()
    {
        var name = BinaryName;
        var baseDir = AppContext.BaseDirectory;
        var candidates = new List<string>
        {
            Path.Combine(baseDir, name),
            Path.Combine(baseDir, "sidecar", name),
            Path.Combine(Paths.Root, name),
        };
        var dir = new DirectoryInfo(baseDir);
        for (int i = 0; i < 6 && dir is not null; i++, dir = dir.Parent)
        {
            candidates.Add(Path.Combine(dir.FullName, "sidecar", "target", "release", name));
            candidates.Add(Path.Combine(dir.FullName, "sidecar", "target", "debug", name));
        }
        return candidates.FirstOrDefault(File.Exists);
    }

    public async Task<bool> EnsureRunningAsync(string? binaryOverride = null, CancellationToken ct = default)
    {
        await launching.WaitAsync(ct);
        try
        {
            if (binaryOverride is null && !renewed)
            {
                renewed = true;
                var binary = FindBinary() ?? DefaultBinary;
                if (binary == DefaultBinary || SetupPlan.Same(Path.GetDirectoryName(binary)!, AppContext.BaseDirectory)) await RenewAsync(binary, ct);
            }
            return await PingAsync(ct) || await LaunchAsync(binaryOverride, ct);
        }
        finally { launching.Release(); }
    }

    public async Task RenewAsync(string binary, CancellationToken ct = default)
    {
        using var bundled = Bundled?.Invoke();
        if (bundled is null) return;
        var old = !Same(binary, bundled);
        if (await PingAsync(ct))
        {
            var running = (await RefreshStatusAsync(ct))?.Version;
            if (old || (running is not null && running != AppVersion))
            {
                Log.Debug($"sidecar: {running ?? "an unknown version"} is running, the app is {AppVersion}: restarting it");
                await ShutdownAsync();
                for (int i = 0; i < 50 && await PingAsync(ct); i++) await Task.Delay(200, ct);
            }
        }
        if (old) Replace(bundled, binary);
    }

    static bool Same(string file, Stream bundled)
    {
        try
        {
            using var f = File.OpenRead(file);
            return f.Length == bundled.Length && SHA256.HashData(f).AsSpan().SequenceEqual(SHA256.HashData(bundled));
        }
        catch { return false; }
        finally { bundled.Position = 0; }
    }

    public static bool Replace(Stream bundled, string binary)
    {
        var part = binary + ".new";
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(binary)!);
            using (var f = File.Create(part)) bundled.CopyTo(f);
            for (int i = 0; ; i++)
            {
                try { File.Move(part, binary, overwrite: true); break; }
                catch (Exception e) when (i < 20 && (e is IOException or UnauthorizedAccessException)) { Thread.Sleep(250); }
            }
            Log.Debug($"sidecar: written to {binary}");
            return true;
        }
        catch (Exception e) { Log.Debug($"sidecar: not written {e.GetType().Name}"); return false; }
    }

    async Task<bool> LaunchAsync(string? binaryOverride, CancellationToken ct)
    {
        var bin = binaryOverride ?? FindBinary();
        if (bin is null || !File.Exists(bin))
        {
            LastError = "katydid-sidecar not found";
            Log.Debug("sidecar: binary not found");
            Changed?.Invoke();
            return false;
        }
        try
        {
            var psi = new ProcessStartInfo(bin, $"--port {port}")
            {
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardOutput = false,
                RedirectStandardError = false,
            };
            if (spawned is not { HasExited: false })
            {
                spawned = Process.Start(psi);
                Log.Debug($"sidecar: launched {bin} on port {port} (pid {spawned?.Id})");
            }
            for (int i = 0; i < 100; i++)
            {
                await Task.Delay(150, ct);
                if (await PingAsync(ct))
                {
                    LastError = null;
                    await RefreshStatusAsync(ct);
                    return true;
                }
                if (spawned is { HasExited: true }) break;
            }
        }
        catch (Exception e)
        {
            LastError = e.Message;
            Log.Debug($"sidecar: launch failed {e.Message}");
        }
        Changed?.Invoke();
        return false;
    }

    public async Task<SidecarStatus?> RefreshStatusAsync(CancellationToken ct = default)
    {
        try
        {
            using var req = Request(HttpMethod.Get, Endpoint("/v1/katydid/status"));
            using var resp = await http.SendAsync(req, ct);
            resp.EnsureSuccessStatusCode();
            var json = await resp.Content.ReadAsStringAsync(ct);
            Status = JsonSerializer.Deserialize<SidecarStatus>(json);
            Running = Status is not null;
            LastError = null;
        }
        catch (Exception e)
        {
            Running = false;
            LastError = e.Message;
        }
        Changed?.Invoke();
        return Status;
    }

    public async Task<bool> SelectProfileAsync(string profile, CancellationToken ct = default)
    {
        try
        {
            var body = JsonSerializer.Serialize(new { profile });
            using var req = Request(HttpMethod.Post, Endpoint("/v1/katydid/profile"), body);
            using var resp = await http.SendAsync(req, ct);
            if (!resp.IsSuccessStatusCode) return false;
            await RefreshStatusAsync(ct);
            return true;
        }
        catch (Exception e) { LastError = e.Message; Changed?.Invoke(); return false; }
    }

    public async Task<bool> StartDownloadAsync(string profile, CancellationToken ct = default)
    {
        try
        {
            var body = JsonSerializer.Serialize(new { profile });
            using var req = Request(HttpMethod.Post, Endpoint("/v1/katydid/download"), body);
            using var resp = await http.SendAsync(req, ct);
            if (!resp.IsSuccessStatusCode) return false;
            await RefreshStatusAsync(ct);
            return true;
        }
        catch (Exception e) { LastError = e.Message; Changed?.Invoke(); return false; }
    }

    public async Task<(bool Ok, SidecarGuard? Guard, string? Error)> LoadForMeetingAsync(string profile, CancellationToken ct = default)
    {
        try
        {
            var body = JsonSerializer.Serialize(new { profile });
            using var req = Request(HttpMethod.Post, Endpoint("/v1/katydid/load"), body);
            using var resp = await http.SendAsync(req, ct);
            var text = await resp.Content.ReadAsStringAsync(ct);
            using var doc = JsonDocument.Parse(text);
            var ok = doc.RootElement.TryGetProperty("ok", out var o) && o.GetBoolean();
            SidecarGuard? guard = doc.RootElement.TryGetProperty("guard", out var g)
                ? JsonSerializer.Deserialize<SidecarGuard>(g.GetRawText()) : null;
            var err = doc.RootElement.TryGetProperty("error", out var er) ? ErrorText(er) : null;
            await RefreshStatusAsync(ct);
            return (ok, guard, err);
        }
        catch (Exception e)
        {
            LastError = e.Message;
            Changed?.Invoke();
            return (false, null, e.Message);
        }
    }

    public static string? ErrorText(JsonElement error) => error.ValueKind switch
    {
        JsonValueKind.String => error.GetString(),
        JsonValueKind.Object when error.TryGetProperty("message", out var m) && m.ValueKind == JsonValueKind.String => m.GetString(),
        JsonValueKind.Null => null,
        _ => error.GetRawText(),
    };

    public async Task<bool> KeepAliveAsync(CancellationToken ct = default)
    {
        try
        {
            using var cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
            cts.CancelAfter(TimeSpan.FromSeconds(5));
            using var req = Request(HttpMethod.Post, Endpoint("/v1/katydid/keepalive"), "{}");
            using var resp = await http.SendAsync(req, cts.Token);
            if (!resp.IsSuccessStatusCode) return true;
            using var doc = JsonDocument.Parse(await resp.Content.ReadAsStringAsync(cts.Token));
            return !doc.RootElement.TryGetProperty("loaded", out var l) || l.ValueKind != JsonValueKind.False;
        }
        catch { return true; }
    }

    public async Task<bool> UnloadAfterMeetingAsync(CancellationToken ct = default)
    {
        try
        {
            using var req = Request(HttpMethod.Post, Endpoint("/v1/katydid/unload"), "{}");
            using var resp = await http.SendAsync(req, ct);
            await RefreshStatusAsync(ct);
            return resp.IsSuccessStatusCode;
        }
        catch { return false; }
    }

    public async Task<DubList?> DubsAsync(CancellationToken ct = default)
    {
        try
        {
            using var cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
            cts.CancelAfter(TimeSpan.FromSeconds(10));
            using var req = Request(HttpMethod.Get, Endpoint("/v1/katydid/dub"));
            using var resp = await http.SendAsync(req, cts.Token);
            return resp.IsSuccessStatusCode ? Dubbing.Parse(await resp.Content.ReadAsStringAsync(cts.Token)) : null;
        }
        catch (Exception e) { Log.Debug($"dub: list failed {e.GetType().Name}"); return null; }
    }

    public Task<string?> StartDubAsync(string source, string target, string quality, string format, string folder) =>
        DubPostAsync("", JsonSerializer.Serialize(new { source, target, quality, format, output_dir = folder }));

    public Task<string?> PauseDubAsync(string id) => DubPostAsync("/pause", JsonSerializer.Serialize(new { id }));
    public Task<string?> ResumeDubAsync(string id) => DubPostAsync("/resume", JsonSerializer.Serialize(new { id }));
    public Task<string?> RemoveDubAsync(string id) => DubPostAsync("/remove", JsonSerializer.Serialize(new { id }));

    public async Task<CaptionStatus?> CaptionsAsync(CancellationToken ct = default)
    {
        try
        {
            using var cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
            cts.CancelAfter(TimeSpan.FromSeconds(10));
            using var req = Request(HttpMethod.Get, Endpoint("/v1/katydid/captions"));
            using var resp = await http.SendAsync(req, cts.Token);
            return resp.IsSuccessStatusCode ? Captions.ParseStatus(await resp.Content.ReadAsStringAsync(cts.Token)) : null;
        }
        catch (Exception e) { Log.Debug($"captions: status failed {e.GetType().Name}"); return null; }
    }

    public Task<string?> StartCaptionsAsync(string source, string target) =>
        PostAsync("/v1/katydid/captions/start", JsonSerializer.Serialize(new { source, target }));

    public Task<string?> StopCaptionsAsync() => PostAsync("/v1/katydid/captions/stop", "{}");

    public async Task<CaptionPoint?> HearCaptionsAsync(byte[] pcm)
    {
        try
        {
            using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(5));
            using var req = Request(HttpMethod.Post, Endpoint("/v1/katydid/captions/hear"));
            req.Content = new ByteArrayContent(pcm);
            using var resp = await http.SendAsync(req, cts.Token).ConfigureAwait(false);
            return resp.IsSuccessStatusCode ? Captions.ParsePoint(await resp.Content.ReadAsStringAsync(cts.Token).ConfigureAwait(false)) : null;
        }
        catch (Exception e) { Log.Debug($"captions: sound not matched {e.GetType().Name}"); return null; }
    }

    Task<string?> DubPostAsync(string action, string body) => PostAsync("/v1/katydid/dub" + action, body);

    async Task<string?> PostAsync(string path, string body)
    {
        try
        {
            using var req = Request(HttpMethod.Post, Endpoint(path), body);
            using var resp = await http.SendAsync(req);
            if (resp.IsSuccessStatusCode) return null;
            using var doc = JsonDocument.Parse(await resp.Content.ReadAsStringAsync());
            return doc.RootElement.TryGetProperty("error", out var e) ? ErrorText(e) ?? "internal" : "internal";
        }
        catch (Exception e) { Log.Debug($"sidecar: {path} failed {e.GetType().Name}"); return "internal"; }
    }

    public async Task ShutdownAsync()
    {
        try
        {
            using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(2));
            using var req = Request(HttpMethod.Post, Endpoint("/v1/katydid/shutdown"), "{}");
            using var resp = await http.SendAsync(req, cts.Token);
        }
        catch { }
        try
        {
            if (spawned is { HasExited: false }) spawned.Kill(entireProcessTree: true);
        }
        catch { }
    }
}
