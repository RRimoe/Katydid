using System.Diagnostics;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using static Katydid.Strings;

namespace Katydid.App;

sealed class CaptionCenter
{
    readonly Controller app;
    readonly DispatcherTimer timer = new() { Interval = TimeSpan.FromSeconds(1) };
    CaptionStrip? strip;
    SystemAudioTap? tap;
    bool asking, holding;
    int turn;

    public CaptionStatus? Status { get; private set; }
    public CaptionFeed? Feed { get; private set; }
    public bool On { get; private set; }
    public bool Busy => On && Status?.Working != false;
    public event Action? Changed;

    public CaptionCenter(Controller app)
    {
        this.app = app;
        timer.Tick += (_, _) => _ = Refresh();
    }

    public async Task<string?> Start(string source, string target)
    {
        await Stop();
        var mine = ++turn;
        await app.EnsureSidecarAsync();
        await app.Dubs.HoldForMeeting();
        holding = true;
        var problem = mine == turn ? await app.Sidecar.StartCaptionsAsync(source, target) : null;
        if (mine != turn) return null;
        if (problem is not null) { Release(); return problem; }
        On = true;
        Status = null;
        Feed = null;
        timer.Start();
        await Refresh();
        return null;
    }

    public async Task Stop()
    {
        if (!On) return;
        turn++;
        On = false;
        timer.Stop();
        CloseStrip();
        Status = null;
        await app.Sidecar.StopCaptionsAsync();
        Release();
        Changed?.Invoke();
    }

    public async Task Refresh()
    {
        if (asking) return;
        asking = true;
        var mine = turn;
        try
        {
            if (await app.Sidecar.CaptionsAsync() is not { } status || mine != turn) return;
            Status = status;
            if (On)
            {
                if (status.Followable) OpenStrip();
                if (status.Job is null or { State: "failed" or "paused" }) CloseStrip();
                if (status.Job is not null && !status.Working) { Release(); timer.Stop(); }
            }
            Changed?.Invoke();
        }
        finally { asking = false; }
    }

    void Release()
    {
        if (!holding) return;
        holding = false;
        if (!app.Listen.Listening) _ = app.Dubs.ReleaseAfterMeeting();
        _ = app.Settings.LocalPreload ? app.PreloadAsync() : app.ReleaseAfterCallAsync();
    }

    void OpenStrip()
    {
        if (tap is not null) return;
        var watch = Stopwatch.StartNew();
        var feed = Feed = new CaptionFeed(app.Sidecar.HearCaptionsAsync, () => watch.Elapsed.TotalSeconds);
        tap = new SystemAudioTap();
        tap.Samples += samples => _ = feed.Hear(samples);
        tap.Start();
        strip = new CaptionStrip(app);
        strip.Show();
    }

    void CloseStrip()
    {
        tap?.Stop();
        tap = null;
        Feed = null;
        strip?.Close();
        strip = null;
    }

    public void ApplyCaptureSetting() => strip?.ApplyCaptureSetting();
    public Window? Strip => strip;
}

sealed class CaptionStrip : Window
{
    readonly Controller app;
    readonly TextBlock original = Ui.Text("", 14, Palette.NightText);
    readonly TextBlock text;
    readonly FrameworkElement frame;
    readonly DispatcherTimer clock = new(DispatcherPriority.Render) { Interval = TimeSpan.FromMilliseconds(40) };

    public CaptionStrip(Controller app)
    {
        this.app = app;
        WindowStyle = WindowStyle.None; AllowsTransparency = true; Background = Brushes.Transparent;
        Topmost = true; ShowInTaskbar = false; ShowActivated = false; ResizeMode = ResizeMode.NoResize;
        FontFamily = Palette.Font; Title = L("用链接准备字幕"); SizeToContent = SizeToContent.Height;
        text = Ui.Text("", app.Settings.SubtitleSize, Brushes.White, FontWeights.Bold);
        text.TextAlignment = original.TextAlignment = TextAlignment.Center;
        var words = Ui.Stack(4, original, text);
        words.VerticalAlignment = VerticalAlignment.Center;
        var stop = Ui.IconButton(Icons.Close, L("关掉字幕"), () => _ = app.Captions.Stop(), Palette.NightText, 32, 14, onDark: true);
        stop.Margin = new Thickness(12, 0, 0, 0);
        var dock = new DockPanel();
        DockPanel.SetDock(stop, Dock.Right);
        dock.Children.Add(stop); dock.Children.Add(words);
        frame = Ui.Floating(new Border { Padding = new Thickness(22, 12, 12, 14), Child = dock }, new SolidColorBrush(Color.FromArgb(0xE6, 0x0F, 0x12, 0x18)), 16, dark: true);
        Content = frame;
        var area = SystemParameters.WorkArea;
        Width = Math.Min(1000, area.Width - 48) + 2 * Ui.ShadowRoom;
        Left = area.Left + (area.Width - Width) / 2;
        Top = area.Bottom - 120;
        SourceInitialized += (_, _) => { Native.MakeNonActivating(this); ApplyCaptureSetting(); };
        MouseLeftButtonDown += (_, e) => { if (e.ButtonState == MouseButtonState.Pressed) try { DragMove(); } catch { } };
        SizeChanged += (_, e) =>
        {
            if (!e.HeightChanged) return;
            Top = e.PreviousSize.Height > 0 ? Top - (e.NewSize.Height - e.PreviousSize.Height) : area.Bottom - e.NewSize.Height - 40 + Ui.ShadowRoom;
        };
        clock.Tick += (_, _) => Tick();
        Loaded += (_, _) => { Tick(); clock.Start(); };
        Closed += (_, _) => clock.Stop();
    }

    public void ApplyCaptureSetting() => Native.SetCaptureVisible(this, app.Settings.ShowInCapture);

    void Tick()
    {
        var feed = app.Captions.Feed;
        var (show, line) = Captions.View(app.Captions.Status, feed?.Point, feed?.Since ?? 0, feed?.Followed == true, feed?.LostFor ?? 0);
        var words = show switch
        {
            CaptionShow.Line => line!.Shown,
            CaptionShow.Waiting => Captions.WaitText(app.Captions.Status?.Wait),
            CaptionShow.Ready => L("字幕准备好了，播放视频吧"),
            CaptionShow.Searching => L("正在找视频放到哪里…"),
            CaptionShow.NotYet => L("这一段还在准备…"),
            _ => "",
        };
        frame.Visibility = show == CaptionShow.Nothing ? Visibility.Hidden : Visibility.Visible;
        if (show == CaptionShow.Nothing) return;
        var above = show == CaptionShow.Line && line!.Translation.Length > 0 && line.Translation != line.Text ? line.Text : "";
        if (original.Text != above) original.Text = above;
        original.Visibility = above.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        if (text.Text != words) text.Text = words;
        text.FontSize = show == CaptionShow.Line ? app.Settings.SubtitleSize : 16;
    }
}

sealed class CaptionWindow : Window
{
    readonly Controller app;
    readonly TextBox source = new();
    readonly TextBlock placeholder = Ui.Text(L("粘贴视频链接，或拖入一个文件"), 14, Palette.Tertiary, wrap: false);
    readonly TextBlock needs = Ui.Helper("");
    readonly TextBlock problem = Ui.Text("", 13, Palette.Danger);
    readonly ContentControl progress = new();
    readonly Button start;
    string target;

    public CaptionWindow(Controller app)
    {
        this.app = app;
        var wanted = app.Settings.CaptionTarget.Length > 0 ? app.Settings.CaptionTarget : Ui.CurrentTarget(app.Settings.Target);
        target = Languages.Targets.Any(t => t.Code == wanted) ? wanted : "en";
        Title = L("用链接准备字幕") + " · " + L("Katydid");
        Width = 680; SizeToContent = SizeToContent.Height; MinWidth = 560; ResizeMode = ResizeMode.CanMinimize;
        Background = Palette.Page; FontFamily = Palette.Font; Icon = AppIcon.Image;
        WindowStartupLocation = WindowStartupLocation.CenterScreen;
        AllowDrop = true;
        start = Ui.Button(L("准备字幕"), () => _ = Begin(), Ui.Kind.Primary, Icons.Subtitles, 44);
        problem.Visibility = Visibility.Collapsed;
        var page = Ui.Stack(16, Head(), Form(), progress);
        page.Margin = new Thickness(28, 44, 28, 28);
        Content = Ui.Frameless(this, page, resizable: false);
        PreviewDragOver += (_, e) => { e.Effects = Dropped(e) is null ? DragDropEffects.None : DragDropEffects.Copy; e.Handled = true; };
        PreviewDrop += (_, e) => { if (Dropped(e) is { } file) source.Text = file; e.Handled = true; };
        KeyDown += (_, e) => { if (e.Key == Key.Escape) Close(); };
        app.Captions.Changed += OnChanged;
        Closed += (_, _) => app.Captions.Changed -= OnChanged;
        Loaded += (_, _) => _ = Open();
        Render();
    }

    async Task Open()
    {
        source.Focus();
        await app.EnsureSidecarAsync();
        await app.Captions.Refresh();
    }

    void OnChanged() => Dispatcher.BeginInvoke(Render);

    static string? Dropped(DragEventArgs e) =>
        e.Data.GetData(DataFormats.FileDrop) is string[] files && files.Length > 0 ? files[0] : e.Data.GetData(DataFormats.UnicodeText) as string;

    static FrameworkElement Head() => Ui.Stack(6,
        Ui.Text(L("用链接准备字幕"), 24, Palette.Ink, FontWeights.Bold),
        Ui.Text(L("Katydid 先听完视频的声音并翻译，你在浏览器里播放时，字幕会和说话的人同步出现。"), 14, Palette.Secondary));

    FrameworkElement Form()
    {
        System.Windows.Automation.AutomationProperties.SetName(source, L("粘贴视频链接，或拖入一个文件"));
        placeholder.IsHitTestVisible = false;
        placeholder.VerticalAlignment = VerticalAlignment.Center;
        source.TextChanged += (_, _) => { placeholder.Visibility = source.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed; Fail(null); };
        source.KeyDown += (_, e) => { if (e.Key == Key.Enter) { e.Handled = true; _ = Begin(); } };
        Ui.StyleField(source);
        var field = Ui.FieldFrame(new Grid { Children = { placeholder, source } }, source);
        var label = Ui.Text(L("翻译成"), 14, Palette.Ink, wrap: false);
        label.VerticalAlignment = VerticalAlignment.Center;
        var language = Ui.Spread(label, Ui.Choice(Languages.Targets.Select(t => (t.Code, t.Name)), target, v => { target = v; app.Settings.CaptionTarget = v; app.Settings.Save(); }));
        return Ui.Card(Ui.Stack(14, field, language, needs, problem, start,
            Ui.Helper(L("视频要开着声音播放，Katydid 靠声音知道放到哪里。暂停、跳转都会自动跟上。"))));
    }

    void Fail(string? text)
    {
        problem.Text = text ?? "";
        problem.Visibility = text is null ? Visibility.Collapsed : Visibility.Visible;
    }

    async Task Begin()
    {
        if (!start.IsEnabled) return;
        if (app.Listen.Listening) { Fail(L("先结束正在听的会议或视频，再准备字幕。")); return; }
        if (Dubbing.Source(source.Text) is not { } from) { Fail(L("这不是视频链接，也不是这台电脑上的文件。")); return; }
        start.IsEnabled = false;
        try
        {
            var error = await app.Captions.Start(from, target);
            Fail(error switch
            {
                null => null,
                "bad_source" => L("这不是视频链接，也不是这台电脑上的文件。"),
                _ => L("本地 AI 没有回应，过一会儿再试。"),
            });
        }
        finally { start.IsEnabled = true; }
    }

    void Render()
    {
        var status = app.Captions.Status;
        var parts = new List<string>();
        if (status?.MissingBytes is > 0 and var bytes) parts.Add(LF("第一次会下载 %@ 的组件。", Dubbing.Size(bytes)));
        if (app.Sidecar.Status is { } local && !local.Profiles.Any(p => p.Selected && p.Installed)) parts.Add(L("还会下载 Katydid 本地 AI 的模型。"));
        needs.Text = string.Join(" ", parts);
        needs.Visibility = parts.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        progress.Content = app.Captions.On ? Card(status) : null;
    }

    FrameworkElement Card(CaptionStatus? status)
    {
        var job = status?.Job;
        var failed = job?.State == "failed";
        var line = job switch
        {
            null => L("正在准备字幕…"),
            { State: "failed" } => Captions.Problem(job.Error),
            _ when status!.Ready => L("字幕准备好了，播放视频吧"),
            { Stage: "listen" or "translate" } => Captions.WaitText(status!.Wait),
            _ => $"{Captions.StageName(job)} · {job.Percent:0}%",
        };
        var title = Ui.Text(job?.Title ?? "", 15, Palette.Ink, Palette.Strong, wrap: false);
        title.TextTrimming = TextTrimming.CharacterEllipsis;
        title.ToolTip = job?.Title;
        var words = Ui.Stack(3, title, Ui.Text(line, 13, failed ? Palette.Danger : status?.Ready == true ? Palette.Success : Palette.Secondary));
        words.VerticalAlignment = VerticalAlignment.Center;
        var stop = Ui.Button(L("关掉字幕"), () => _ = app.Captions.Stop(), height: 32);
        stop.Margin = new Thickness(12, 0, 0, 0);
        var row = new DockPanel();
        DockPanel.SetDock(stop, Dock.Right);
        row.Children.Add(stop); row.Children.Add(words);
        return Ui.Card(row, new Thickness(16, 14, 12, 14));
    }
}
