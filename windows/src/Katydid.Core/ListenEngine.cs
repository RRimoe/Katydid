using System.Threading.Channels;

namespace Katydid;

public sealed class ListenEngine
{
    readonly LingClient ling;
    readonly Translator translator;
    readonly SessionStore store;
    readonly NotesEngine notes;
    readonly AppSettings settings;
    readonly object gate = new();

    IAudioSource? source;
    Channel<(short[] buf, double at)>? audio;
    long began;
    IAudioWriter? recorder;
    public RoomMix? Mix => recorder as RoomMix;
    RoomMix? roomMix;
    Task? worker;
    Segmenter? segmenter;
    readonly Dictionary<int, Heard?> done = [];
    readonly Dictionary<int, Segment> segments = [];
    readonly Dictionary<int, Task<float[]?>> prints = [];
    VoiceClusterer clusterer = new();
    public IVoiceprint? Voiceprint { get; set; }
    readonly List<Task> inFlight = [];
    readonly SortedDictionary<int, string> drafts = [];
    readonly SortedDictionary<int, string> draftTranslations = [];
    bool drafting;
    CancellationTokenSource? draftTranslateCts;
    string? lastDraftSrc, lastDraftBefore, lastDraftDst;
    DateTime lastSpeechAt = DateTime.MinValue, lastCutAt = DateTime.MinValue;
    readonly SortedDictionary<int, string> said = [];
    readonly SortedDictionary<int, string> saidDst = [];
    (int Index, string Text, int Spoken)? sentenceDraft;
    bool askingSubject;
    int subjectAt;
    public const int SubjectFirst = 10, SubjectEvery = 30, SubjectLines = 14;
    int draftedIndex, draftedAt, draftedTranslatedIndex, draftedTranslatedAt, slowDrafts;
    public const double DraftEvery = 1.25, DraftTranslateEvery = 2.0, DraftSlow = 2.5;
    public const double LocalPause = 0.4, LocalLongest = 4.5;
    public static double LocalLength(int pending) => pending >= 2 ? Segmenter.MaxLength : LocalLongest;
    public static bool VideoDrafts { get; set; }
    public const int SlowDrafts = 3, DraftBacklog = 3;
    int nextToDeliver = 1, lineCount;
    TranscriptLine? last;
    double lastEnd;
    bool lastForced;
    bool video;
    public bool Video => video;
    string? hint, candidate;
    int candidateVotes;

    public bool Listening { get; private set; }
    public string? SessionId { get; private set; }
    public string? Spoken => hint;
    public int Pending { get { lock (gate) return segments.Count; } }
    public bool ActiveSpeech { get { lock (gate) return segments.Count > 0 || (DateTime.UtcNow - lastSpeechAt).TotalSeconds < 2.5; } }
    public string? Draft { get { lock (gate) return drafts.Count == 0 ? null : string.Join(" ", drafts.Values); } }
    public string? DraftTranslation { get { lock (gate) return draftTranslations.Count == 0 ? null : string.Join(" ", draftTranslations.Values); } }
    public LingException.Kind? Problem { get; private set; }
    public int ProblemStatus { get; private set; }
    int serverErrors;
    public const int ServerErrorsShown = 3;
    public static bool IsServerError(LingException.Kind kind, int status) => kind == LingException.Kind.Http && status >= 500;

    public static (string? Title, string Body, bool Settings) Words(LingException.Kind kind, int status, string service, string? hear = null)
    {
        var ling = service == "Ling";
        if (kind == LingException.Kind.Http && status is 400 or 404 or 415 or 422 && !ling)
            return (Strings.LF("%@ 听不了声音。", hear ?? service), Strings.L("在 设置 › AI 服务 里换一个"), true);
        return kind switch
        {
            LingException.Kind.Http when status >= 500 => (null, Strings.LF("%@ 暂时出错（HTTP %lld），稍后再试。", service, status), false),
            LingException.Kind.RateLimited => ling ?(Strings.L("Ling 太忙"), Strings.L("稍后会自动重试。"), false) : (null, Strings.LF("%@ 太忙，稍后再试", service), false),
            LingException.Kind.InvalidKey => (ling ? Strings.L("Ling key 无效") : Strings.LF("%@ 的 key 无效", service), Strings.L("去设置里换一个 key。"), true),
            LingException.Kind.NoKey => (ling ? Strings.L("Ling key 无效") : Strings.LF("需要 %@ 的 key 才能听", service), Strings.L("去设置里换一个 key。"), true),
            _ => (null, Strings.LF("字幕和纪要等 %@ 恢复 · 连上后自动继续", service), false),
        };
    }

    public void ClearProblem() { Problem = null; Changed?.Invoke(); }

    public void SimulateProblem(string kind)
    {
        var parts = kind.Split(' ');
        Problem = Enum.TryParse<LingException.Kind>(parts[0], true, out var k) ? k : null;
        ProblemStatus = parts.Length > 1 && int.TryParse(parts[1], out var s) ? s : 0;
        Changed?.Invoke();
    }
    public double Level { get; private set; }
    public event Action? Changed;

    public ListenEngine(LingClient ling, Translator translator, SessionStore store, NotesEngine notes, AppSettings settings)
    {
        this.ling = ling; this.translator = translator; this.store = store; this.notes = notes; this.settings = settings;
        translator.Glossary = notes.Glossary;
    }

    public string Target => settings.TargetCode;

    public bool Room { get; private set; }

    public bool RoomSide { get; }
    public const int RoomIDs = 1_000_000;
    public EchoFilter? Echo { get; set; }
    public LoudnessLog? Loudness { get; set; }
    double offset;
    Channel<(Segment seg, Heard heard, double at, double queued)>? held;
    Task? holding;
    CancellationTokenSource? flush;
    readonly Dictionary<int, double> emitted = [];

    public LiveFixes? Fixes { get; set; }

    public void DebugHeard(string text, string lang)
    {
        if (!Listening || SessionId is null) return;
        var start = Math.Max(lastEnd + 2, System.Diagnostics.Stopwatch.GetElapsedTime(began).TotalSeconds);
        Segment seg;
        lock (gate) seg = new Segment(++debugSegments, start, new short[Segmenter.Rate / 2]);
        Record(seg, new Heard(lang, text, null));
        Changed?.Invoke();
    }
    int debugSegments = 100_000;

    public ListenEngine(LingClient ling, Translator translator, SessionStore store, NotesEngine notes, AppSettings settings, bool roomSide)
        : this(ling, translator, store, notes, settings) { RoomSide = roomSide; }

    public void Start(IAudioSource from, bool room = false)
    {
        if (Listening || RoomSide) return;
        var session = store.Begin();
        var since = System.Diagnostics.Stopwatch.GetTimestamp();
        SessionId = session.Id;
        Room = room;
        if (room) store.MarkRoom(session.Id);
        if (settings.RecordAudio && store.Audio is { } files && from is not SilentSource)
        {
            var path = Recording.Partial(Recording.SystemAudio(session.Id));
            try
            {
                Directory.CreateDirectory(Path.GetDirectoryName(path)!);
                recorder = files.Open(path) is { } file ? new RoomMix(file) : null;
            }
            catch (Exception e) { Log.Debug($"listen: recording not started {e.GetType().Name}"); }
            if (recorder is null) Log.Debug("listen: no recording, the encoder refused");
        }
        Begin(from, room, 0, since);
        Fixes?.MeetingStarted();
        notes.Language = () => Languages.EnglishName(settings.NotesCode);
        notes.Begin(session.Id);
        Log.Debug($"listen: started {session.Id} target={Target}");
        Changed?.Invoke();
    }

    public void Join(IAudioSource mic, string sessionId, DateTimeOffset startedAt, RoomMix? mix = null)
    {
        if (Listening || !RoomSide) return;
        SessionId = sessionId;
        roomMix = mix;
        Room = true;
        store.MarkRoom(sessionId);
        Begin(mic, true, Math.Max(0, (DateTimeOffset.Now - startedAt).TotalSeconds));
        if (Echo is { } echo)
        {
            held = Channel.CreateUnbounded<(Segment, Heard, double, double)>(new UnboundedChannelOptions { SingleReader = true });
            flush = new CancellationTokenSource();
            holding = Hold(held.Reader, echo, flush.Token);
        }
        Log.Debug($"listen: room side joined {sessionId} at {offset:F1}s");
        Changed?.Invoke();
    }

    void Begin(IAudioSource from, bool room, double at, long? since = null)
    {
        lock (gate)
        {
            done.Clear(); segments.Clear(); inFlight.Clear(); prints.Clear(); clusterer = new(); emitted.Clear();
            said.Clear(); saidDst.Clear(); sentenceDraft = null; askingSubject = false; subjectAt = 0; translator.Subject = null;
            drafts.Clear(); draftTranslations.Clear(); drafting = false; draftedIndex = 0; draftedAt = 0; draftedTranslatedIndex = 0; draftedTranslatedAt = 0; slowDrafts = 0;
            CancelDraftTranslateLocked();
            lastDraftSrc = lastDraftBefore = lastDraftDst = null;
            lastSpeechAt = DateTime.MinValue; lastCutAt = DateTime.MinValue;
            nextToDeliver = 1; lineCount = RoomSide ? RoomIDs : 0; last = null; lastEnd = 0; lastForced = false;
            hint = null; candidate = null; candidateVotes = 0; Problem = null; serverErrors = 0;
        }
        offset = at;
        video = settings.ForVideo && !RoomSide;
        segmenter = ling.Transcribes
            ? new Segmenter(room ? new VoiceGate() : null) { PauseAfter = LocalPause, Longest = LocalLongest }
            : new Segmenter(room ? new VoiceGate() : null);
        segmenter.Emitted += Send;
        audio = Channel.CreateUnbounded<(short[], double)>(new UnboundedChannelOptions { SingleReader = true });
        var reader = audio.Reader;
        began = since ?? System.Diagnostics.Stopwatch.GetTimestamp();
        long fed = 0;
        worker = Task.Run(async () =>
        {
            await foreach (var (buf, at) in reader.ReadAllAsync())
            {
                if (Recording.Behind(at, fed, buf.Length) is > 0 and var gap)
                {
                    var silence = new short[gap];
                    segmenter.Feed(silence);
                    Record(silence, fed);
                    fed += gap;
                }
                Record(buf, fed);
                fed += buf.Length;
                Level = Rms(buf);
                if (Level >= Segmenter.Threshold) lastSpeechAt = DateTime.UtcNow;
                if (!RoomSide && Echo is { } echo && Level >= Segmenter.Threshold) echo.Gate.Hold();
                if (!RoomSide) Loudness?.Add(Level >= Segmenter.Threshold);
                if (ling.Transcribes) segmenter.Longest = LocalLength(Pending);
                segmenter.Feed(buf);
                segmenter.ApplyPendingCut();
                DraftNow();
            }
            segmenter.Flush();
        });
        source = from;
        source.Samples += OnSamples;
        source.Start();
        Listening = true;
    }

    async Task Hold(ChannelReader<(Segment seg, Heard heard, double at, double queued)> reader, EchoFilter echo, CancellationToken stopping)
    {
        await foreach (var (seg, heard, at, queued) in reader.ReadAllAsync())
        {
            var h = new EchoMatch.Heard(heard.Original, at - seg.Seconds, at);
            if (!echo.Quiet(h))
            {
                var wait = queued + EchoMatch.Hold - echo.Gate.Clock();
                if (wait > 0) try { await Task.Delay(TimeSpan.FromSeconds(wait), stopping); } catch (OperationCanceledException) { }
            }
            if (echo.IsEcho(h)) { Log.Debug($"listen: room line dropped as an echo ({heard.Original.Length} chars)"); continue; }
            Record(seg, heard);
            Changed?.Invoke();
        }
    }

    void CancelDraftTranslateLocked()
    {
        var cts = draftTranslateCts;
        draftTranslateCts = null;
        if (cts is not null) { try { cts.Cancel(); } catch { } cts.Dispose(); }
    }

    static bool EndsSentence(string text)
    {
        var t = text.TrimEnd();
        return t.Length > 0 && ".!?。！？".Contains(t[^1]);
    }

    public static bool ConfirmsSentenceEnd(string earlier, string later)
    {
        var e = earlier.TrimEnd();
        var l = later.Trim();
        if (!EndsSentence(e) || l.Length <= e.Length + 1) return false;
        var head = l[..(e.Length + 2)];
        int stop = head.LastIndexOfAny(".!?。！？".ToCharArray());
        if (stop < Math.Max(0, head.Length - 5)) return false;
        var next = l[(stop + 1)..].FirstOrDefault(char.IsLetter);
        return next != default && !char.IsLower(next);
    }

    void DraftNow()
    {
        if (RoomSide || video && !VideoDrafts || !ling.Transcribes || segmenter is not { } s) return;
        short[]? pcm;
        int index = s.Next, spoken = s.SpokenSamples;
        string? lang;
        bool skipVad = !Room;
        lock (gate)
        {
            if (drafting || slowDrafts >= SlowDrafts || segments.Count >= DraftBacklog) return;
            var from = index == draftedIndex ? draftedAt : 0;
            if (spoken - from < DraftEvery * Segmenter.Rate) return;
            if ((pcm = s.Speaking()) is null) return;
            drafting = true; draftedIndex = index; draftedAt = spoken; lang = hint;
        }
        var session = SessionId;
        _ = Task.Run(async () =>
        {
            string? text = null;
            var started = DateTime.UtcNow;
            try { text = await translator.Draft(Wav.Bytes(pcm), lang, skipVad: skipVad); }
            catch (LingException e) { Log.Debug($"listen: draft failed {e.Message}"); }
            bool translateDraft = false;
            string? before = null, beforeDst = null;
            CancellationToken draftCancel = default;
            lock (gate)
            {
                if (session == SessionId)
                {
                    drafting = false;
                    slowDrafts = (DateTime.UtcNow - started).TotalSeconds > DraftSlow ? slowDrafts + 1 : 0;
                    if (text is not null && Listening && index >= nextToDeliver && !segments.ContainsKey(index) && !done.ContainsKey(index))
                    {
                        drafts[index] = text;
                        if (sentenceDraft is { } end && end.Index != index) sentenceDraft = null;
                        if (sentenceDraft is { } held && segments.Count == 0 && ConfirmsSentenceEnd(held.Text, text)
                            && (DateTime.UtcNow - lastCutAt).TotalSeconds >= 1.5)
                        {
                            lastCutAt = DateTime.UtcNow;
                            sentenceDraft = null;
                            s.RequestCut(index, held.Spoken);
                        }
                        else if (spoken >= 1.5 * Segmenter.Rate && EndsSentence(text) && text.Count(char.IsLetter) >= 12)
                            sentenceDraft = (index, text, spoken);
                        var trFrom = index == draftedTranslatedIndex ? draftedTranslatedAt : 0;
                        if (ling.Config.IsLocalEngine && ling.Usable && segments.Count == 0
                            && spoken - trFrom >= DraftTranslateEvery * Segmenter.Rate
                            && text != lastDraftSrc
                            && text.Length >= 8 && text.Count(char.IsLetterOrDigit) >= 6
                            && !Languages.Same(lang ?? "en", Target))
                        {
                            draftedTranslatedIndex = index;
                            draftedTranslatedAt = spoken;
                            CancelDraftTranslateLocked();
                            draftTranslateCts = new CancellationTokenSource();
                            draftCancel = draftTranslateCts.Token;
                            before = said.Where(k => k.Key < index).Select(k => k.Value).LastOrDefault();
                            beforeDst = BeforeDstLocked(index);
                            translateDraft = true;
                        }
                    }
                }
            }
            if (text is not null) Changed?.Invoke();
            if (translateDraft && text is not null)
            {
                var target = Target;
                var src = lang ?? "auto";
                var dst = await translator.Translate(text, src, target, Translator.Kind.Draft, Priority.Translate,
                    before: before, beforeDst: beforeDst, cancel: draftCancel, onDelta: partial =>
                    {
                        bool updated = false;
                        lock (gate)
                        {
                            if (!draftCancel.IsCancellationRequested && session == SessionId && Listening
                                && index >= nextToDeliver && !segments.ContainsKey(index) && !done.ContainsKey(index))
                            {
                                draftTranslations[index] = partial;
                                updated = true;
                            }
                        }
                        if (updated) Changed?.Invoke();
                    });
                bool updatedFinal = false;
                lock (gate)
                {
                    if (!draftCancel.IsCancellationRequested && session == SessionId && dst is not null)
                    {
                        lastDraftSrc = text; lastDraftBefore = before; lastDraftDst = dst;
                        if (Listening && index >= nextToDeliver && !segments.ContainsKey(index) && !done.ContainsKey(index))
                        {
                            draftTranslations[index] = dst;
                            updatedFinal = true;
                        }
                    }
                }
                if (updatedFinal) Changed?.Invoke();
            }
        });
    }

    void Streamed(int index, string partial)
    {
        if (RoomSide) return;
        bool updated = false;
        lock (gate)
        {
            if (Listening && index >= nextToDeliver && !done.ContainsKey(index))
            {
                draftTranslations[index] = partial;
                updated = true;
            }
        }
        if (updated) Changed?.Invoke();
    }

    string? CachedDraft(int index, string text)
    {
        lock (gate)
        {
            if (text == lastDraftSrc && Before(index) == lastDraftBefore) return lastDraftDst;
            return null;
        }
    }

    void Said(int index, string text)
    {
        lock (gate)
        {
            said[index] = text;
            while (said.Count > SubjectLines) said.Remove(said.Keys.First());
            if (!RoomSide && !video && index >= nextToDeliver) drafts[index] = text;
        }
        AskSubject();
        Changed?.Invoke();
    }

    string? Before(int index)
    {
        lock (gate) return said.Where(s => s.Key < index).Select(s => s.Value).LastOrDefault();
    }

    string? BeforeDst(int index)
    {
        lock (gate) return BeforeDstLocked(index);
    }

    string? BeforeDstLocked(int index)
    {
        var key = said.Keys.Where(k => k < index).DefaultIfEmpty(0).Max();
        return key > 0 && saidDst.TryGetValue(key, out var dst) ? dst : null;
    }

    void AskSubject()
    {
        List<string> lines;
        lock (gate)
        {
            if (askingSubject || said.Count == 0) return;
            var heard = said.Keys.Last();
            if (heard < (subjectAt == 0 ? SubjectFirst : subjectAt + SubjectEvery)) return;
            askingSubject = true; subjectAt = heard;
            lines = said.Values.ToList();
        }
        var session = SessionId;
        _ = Task.Run(async () =>
        {
            var subject = await translator.AskSubject(lines);
            lock (gate)
            {
                if (session != SessionId) return;
                askingSubject = false;
                if (subject is not null) translator.Subject = subject;
            }
            if (subject is not null) Log.Debug($"listen: subject known ({subject.Length} chars)");
        });
    }

    void OnSamples(short[] buf) => audio?.Writer.TryWrite((buf, System.Diagnostics.Stopwatch.GetElapsedTime(began).TotalSeconds));

    void Record(short[] pcm, long fed)
    {
        if (RoomSide)
        {
            roomMix?.Room(pcm, (long)Math.Round(offset * Segmenter.Rate) + fed);
            return;
        }
        if (recorder is null) return;
        try { recorder.Write(pcm); }
        catch (Exception e)
        {
            Log.Debug($"listen: recording failed {e.GetType().Name} 0x{e.HResult:X8}, stopped");
            CloseRecording();
        }
    }

    void CloseRecording()
    {
        var r = recorder;
        recorder = null;
        try { r?.Close(); } catch (Exception e) { Log.Debug($"listen: recording close failed {e.GetType().Name}"); }
    }

    public void SwitchSource(IAudioSource to, bool room)
    {
        if (!Listening || SessionId is not { } id) return;
        if (source is not null) { source.Samples -= OnSamples; source.Stop(); }
        if (room) store.MarkRoom(id);
        Room = room;
        if (segmenter is not null) segmenter.Gate = room ? new VoiceGate() : null;
        source = to;
        source.Samples += OnSamples;
        source.Start();
        Log.Debug($"listen: now {(room ? "the room" : "the computer")}");
        Changed?.Invoke();
    }

    static double Rms(short[] buf)
    {
        if (buf.Length == 0) return 0;
        double sum = 0;
        foreach (var s in buf) sum += (double)s * s;
        return Math.Sqrt(sum / buf.Length) / 32768;
    }

    public async Task Stop(DateTimeOffset? endedAt = null)
    {
        if (!Listening) return;
        Listening = false;
        if (source is not null) { source.Samples -= OnSamples; source.Stop(); }
        audio?.Writer.TryComplete();
        if (worker is not null) await worker;
        Task[] waiting;
        lock (gate) waiting = inFlight.ToArray();
        CloseRecording();
        roomMix = null;
        await Task.WhenAny(Task.WhenAll(waiting), Task.Delay(15_000));
        var id = SessionId!;
        lock (gate) { CancelDraftTranslateLocked(); drafts.Clear(); draftTranslations.Clear(); }
        if (RoomSide)
        {
            held?.Writer.TryComplete();
            flush?.Cancel();
            if (holding is not null) await holding;
            held = null; holding = null;
            Log.Debug($"listen: room side stopped, {lineCount - RoomIDs} lines");
            Changed?.Invoke();
            return;
        }
        store.End(id, endedAt);
        Log.Debug($"listen: stopped {id}, {lineCount} lines");
        Changed?.Invoke();
        if (video) notes.Leave(); else _ = notes.Finish();
    }

    void Send(Segment seg)
    {
        var wav = Wav.Bytes(seg.Samples);
        string? lang;
        bool skipVad = !Room;
        lock (gate)
        {
            CancelDraftTranslateLocked();
            segments[seg.Index] = seg; lang = hint;
            if (Echo is { } echo) emitted[seg.Index] = echo.Gate.Clock();
            if (settings.SpeakerVoices && !video && Voiceprint is { } vp) prints[seg.Index] = Task.Run(() => vp.Embed(seg.Samples));
        }
        Changed?.Invoke();
        var task = Task.Run(async () =>
        {
            Heard? heard = null;
            var started = DateTime.UtcNow;
            try
            {
                heard = await translator.Hear(wav, Target, lang, said: t => Said(seg.Index, t), before: () => Before(seg.Index), beforeDst: () => BeforeDst(seg.Index),
                    streamed: partial => Streamed(seg.Index, partial), cached: t => CachedDraft(seg.Index, t), skipVad: skipVad);
                Interlocked.Exchange(ref serverErrors, 0);
                Problem = null;
            }
            catch (LingException e)
            {
                var server = IsServerError(e.Failure, e.Status);
                if (!server) Interlocked.Exchange(ref serverErrors, 0);
                if (!server || Interlocked.Increment(ref serverErrors) >= ServerErrorsShown)
                {
                    Problem = e.Failure is LingException.Kind.Hijacked or LingException.Kind.Parse ? null : e.Failure;
                    ProblemStatus = e.Status;
                }
                Log.Debug($"listen: segment {seg.Index} failed {e.Message}");
            }
            Log.Debug($"listen: segment {seg.Index} {seg.Seconds:F1}s -> {(heard is null ? "nothing" : heard.Lang)} in {(DateTime.UtcNow - started).TotalMilliseconds:F0} ms");
            lock (gate)
            {
                done[seg.Index] = heard;
                if (heard?.Translation is { } dst && heard.Original.Length > 0)
                {
                    saidDst[seg.Index] = dst;
                    while (saidDst.Count > SubjectLines) saidDst.Remove(saidDst.Keys.First());
                }
                if (!RoomSide && heard?.Translation is { } tr && seg.Index >= nextToDeliver)
                    draftTranslations[seg.Index] = tr;
            }
            Deliver();
        });
        lock (gate) { inFlight.Add(task); inFlight.RemoveAll(t => t.IsCompleted); }
    }

    void Deliver()
    {
        var ready = new List<(Segment seg, Heard? heard)>();
        lock (gate)
        {
            while (done.Remove(nextToDeliver, out var heard))
            {
                ready.Add((segments[nextToDeliver], heard));
                segments.Remove(nextToDeliver);
                drafts.Remove(nextToDeliver);
                draftTranslations.Remove(nextToDeliver);
                nextToDeliver++;
            }
        }
        foreach (var (seg, heard) in ready)
        {
            if (heard is null) continue;
            if (!RoomSide && Echo is { } words && !string.IsNullOrWhiteSpace(heard.Original)) words.Gate.HeardWords();
            if (RoomSide && held is { } h && Echo is { } echo) h.Writer.TryWrite((seg, heard, EmittedAt(seg), echo.Gate.Clock()));
            else Record(seg, heard);
        }
        if (ready.Count > 0) Changed?.Invoke();
    }

    double EmittedAt(Segment seg)
    {
        lock (gate) return emitted.Remove(seg.Index, out var at) ? at : Echo?.Gate.Clock() ?? 0;
    }

    void Record(Segment seg, Heard heard)
    {
        var id = SessionId!;
        var target = Target;
        if (!RoomSide && Echo is { } echo)
        {
            var at = EmittedAt(seg);
            echo.Online(new EchoMatch.Heard(heard.Original, at - seg.Seconds, at));
        }
        lock (gate)
        {
            if (hint is null) hint = heard.Lang;
            else if (heard.Lang != hint)
            {
                if (candidate == heard.Lang) candidateVotes++; else { candidate = heard.Lang; candidateVotes = 1; }
                if (candidateVotes >= 2) { hint = candidate; candidate = null; candidateVotes = 0; }
            }
            else { candidate = null; candidateVotes = 0; }
        }

        int? voice = null;
        Task<float[]?>? print;
        lock (gate) { prints.Remove(seg.Index, out print); }
        if (print is not null && heard.Original.Count(char.IsLetter) >= 2)
        {
            var v = print.Wait(3000) ? print.Result : null;
            if (v is not null) lock (gate) voice = clusterer.Label(v, seg.Seconds);
        }

        TranscriptLine line;
        bool joined = false;
        lock (gate)
        {
            if (!video && last is not null && Continues(last, seg.Start - lastEnd, heard, lastForced) && (voice is null || last.Voice is null || voice == last.Voice))
            {
                last.Src = Join(last.Src, heard.Original, heard.Lang);
                last.Dst = last.Dst is null || heard.Translation is null ? null : Join(last.Dst, heard.Translation, target);
                line = last;
                joined = true;
            }
            else
            {
                line = new TranscriptLine
                {
                    Id = $"h{++lineCount}-{(RoomSide ? RoomIDs : 0) + seg.Index}", T = Math.Round(offset + seg.Start, 3), Speaker = "them",
                    Src = heard.Original, Dst = heard.Translation, SrcLang = heard.Lang, DstLang = target, Voice = voice,
                    Via = RoomSide || settings.ListensToRoom ? "room" : null,
                };
                last = line;
            }
            lastEnd = seg.Start + seg.Seconds;
            lastForced = seg.Forced;
        }
        if (joined) store.Replace(id, line.Copy()); else store.Append(id, line.Copy());
        Fixes?.ApplyKnown(id, line.Id);

        var retranslate = (joined && !settings.NotesAfter || line.Dst is null) && line.SrcLang != target;
        var context = line.SrcLang != target && ling.Usable ? Fixes?.Context(id, line.Id) : null;
        if (retranslate || context is not null)
        {
            var src = line.Src;
            var lineId = line.Id;
            _ = Task.Run(async () =>
            {
                string? dst = null;
                if (context is not null && Fixes is { } fixes
                    && await translator.TranslateFixing(src, line.SrcLang, target, context, line.Dst is null ? Priority.Translate : Priority.Notes) is { } got)
                {
                    lock (gate) if (line.Src != src) return;
                    dst = got.Translation;
                    fixes.Received(id, lineId, got.Edits);
                }
                if (dst is null && !retranslate) return;
                dst ??= await translator.Translate(src, line.SrcLang, target, Translator.Kind.Sentence, lingTried: context is not null);
                TranscriptLine copy;
                lock (gate)
                {
                    if (dst is null || line.Src != src) return;
                    line.Dst = dst;
                    copy = line.Copy();
                }
                store.Replace(id, copy);
                Changed?.Invoke();
            });
        }
    }

    public static bool Continues(TranscriptLine last, double gap, Heard next, bool forced = false)
    {
        if (gap > 0.8 || last.SrcLang != next.Lang) return false;
        var text = last.Src.TrimEnd();
        if (text.Length == 0 || "!?！？…".Contains(text[^1]) || text.EndsWith("..")) return false;
        if (text[^1] is '.' or '。' && !forced && !char.IsLower(next.Original.TrimStart().FirstOrDefault())) return false;
        bool cjk = next.Lang.StartsWith("zh") || next.Lang.StartsWith("ja") || next.Lang.StartsWith("ko");
        int size = cjk ? text.Length + next.Original.Length : (text + " " + next.Original).Split(' ', StringSplitOptions.RemoveEmptyEntries).Length;
        return size <= (cjk ? 80 : 45);
    }

    public static string Join(string a, string b, string lang)
    {
        bool cjk = lang.StartsWith("zh") || lang.StartsWith("ja");
        a = a.TrimEnd(); b = b.TrimStart();
        if (a.Length > 1 && a[^1] is '.' or '。' && a[^2] != '.') a = a[..^1];
        if (cjk) return a + b;
        return a + " " + b;
    }
}
