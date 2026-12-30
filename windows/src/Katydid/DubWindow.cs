using System.Diagnostics;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using static Katydid.Strings;

namespace Katydid.App;

sealed class DubCenter
{
    readonly Controller app;
    readonly DispatcherTimer timer = new() { Interval = TimeSpan.FromSeconds(1) };
    readonly HashSet<string> followed = [];
    readonly HashSet<string> heldForMeeting = [];
    bool asking;

    public DubList? List { get; private set; }
    public bool Busy => List?.Jobs.Any(j => j.Active) == true;
    public event Action? Changed;

    public DubCenter(Controller app)
    {
        this.app = app;
        timer.Tick += (_, _) => _ = Refresh();
    }

    public async Task Refresh()
    {
        if (asking) return;
        asking = true;
        try
        {
            if (await app.Sidecar.DubsAsync() is not { } list) return;
            List = list;
            var worked = followed.Count > 0;
            foreach (var job in list.Jobs)
            {
                if (job.Active) followed.Add(job.Id);
                else if (followed.Remove(job.Id)) Tell(job);
            }
            if (Busy) timer.Start(); else timer.Stop();
            if (worked && !Busy) _ = app.PreloadAsync();
            Changed?.Invoke();
        }
        finally { asking = false; }
    }

    void Tell(DubJob job)
    {
        if (app.DubWindowActive) return;
        if (job.State == "done") app.Toast(L("视频配音好了"), job.Title, app.ShowDub);
        else if (job.State == "failed") app.Toast(L("视频没能配音"), Dubbing.Problem(job.Error), app.ShowDub);
    }

    public async Task<string?> Start(string source, string target, string quality, string format, string folder)
    {
        await app.EnsureSidecarAsync();
        var problem = await app.Sidecar.StartDubAsync(source, target, quality, format, folder);
        await Refresh();
        return problem;
    }

    public async Task Pause(string id) { await app.Sidecar.PauseDubAsync(id); await Refresh(); }
    public async Task Resume(string id) { heldForMeeting.Remove(id); await app.Sidecar.ResumeDubAsync(id); await Refresh(); }
    public async Task Remove(string id) { followed.Remove(id); heldForMeeting.Remove(id); await app.Sidecar.RemoveDubAsync(id); await Refresh(); }

    public async Task HoldForMeeting()
    {
        foreach (var job in List?.Jobs.Where(j => j.Active).ToList() ?? [])
        {
            heldForMeeting.Add(job.Id);
            await app.Sidecar.PauseDubAsync(job.Id);
        }
        if (heldForMeeting.Count > 0) await Refresh();
    }

    public async Task ReleaseAfterMeeting()
    {
        if (heldForMeeting.Count == 0) return;
        foreach (var id in heldForMeeting.Order().ToList()) await app.Sidecar.ResumeDubAsync(id);
        heldForMeeting.Clear();
        await Refresh();
    }

    public bool Held(string id) => heldForMeeting.Contains(id);
}

sealed class DubWindow : Window
{
    readonly Controller app;
    readonly TextBox source = new();
    readonly TextBlock placeholder = Ui.Text(L("粘贴视频链接，或拖入一个文件"), 14, Palette.Tertiary, wrap: false);
    readonly TextBlock hint = Ui.Helper("");
    readonly TextBlock formatHint = Ui.Helper("");
    readonly TextBlock needs = Ui.Helper("");
    readonly TextBlock place = Ui.Text("", 13, Palette.Secondary, wrap: false);
    readonly TextBlock problem = Ui.Text("", 13, Palette.Danger);
    readonly StackPanel jobs = new();
    readonly Button start;
    string target, quality, format, folder;
    string shown = "";

    public DubWindow(Controller app)
    {
        this.app = app;
        target = Dubbing.Targets.Contains(app.Settings.DubTarget) ? app.Settings.DubTarget : Dubbing.TargetFor(Ui.CurrentTarget(app.Settings.Target));
        quality = app.Settings.DubQuality is "fast" or "cinema" ? app.Settings.DubQuality : "balanced";
        format = app.Settings.DubFormat == "mkv" ? "mkv" : "mp4";
        folder = app.Settings.DubFolder.Length > 0 ? app.Settings.DubFolder : Dubbing.DefaultFolder;
        Title = L("给视频配音") + " · " + L("Katydid");
        Width = 720; Height = Math.Min(760, SystemParameters.WorkArea.Height - 24); MinWidth = 600; MinHeight = 480;
        Background = Palette.Page; FontFamily = Palette.Font; Icon = AppIcon.Image;
        WindowStartupLocation = WindowStartupLocation.CenterScreen;
        AllowDrop = true;
        start = Ui.Button(L("开始配音"), () => _ = Begin(), Ui.Kind.Primary, Icons.Wave, 44);
        problem.Visibility = Visibility.Collapsed;
        var page = Ui.Stack(16, Head(), Form(), jobs);
        page.Margin = new Thickness(28, 44, 28, 28);
        Content = Ui.Frameless(this, new ScrollViewer { Content = page, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, Focusable = false });
        PreviewDragOver += (_, e) => { e.Effects = Dropped(e) is null ? DragDropEffects.None : DragDropEffects.Copy; e.Handled = true; };
        PreviewDrop += (_, e) => { if (Dropped(e) is { } file) source.Text = file; e.Handled = true; };
        KeyDown += (_, e) => { if (e.Key == Key.Escape) Close(); };
        app.Dubs.Changed += OnChanged;
        app.Sidecar.Changed += OnChanged;
        Closed += (_, _) => { app.Dubs.Changed -= OnChanged; app.Sidecar.Changed -= OnChanged; };
        Loaded += (_, _) => _ = Open();
        Describe();
        RenderJobs();
    }

    async Task Open()
    {
        source.Focus();
        await app.EnsureSidecarAsync();
        await app.Dubs.Refresh();
    }

    void OnChanged() => Dispatcher.BeginInvoke(() => { Describe(); RenderJobs(); });

    static string? Dropped(DragEventArgs e) =>
        e.Data.GetData(DataFormats.FileDrop) is string[] files && files.Length > 0 ? files[0] : e.Data.GetData(DataFormats.UnicodeText) as string;

    static FrameworkElement Head() => Ui.Stack(6,
        Ui.Text(L("给视频配音"), 24, Palette.Ink, FontWeights.Bold),
        Ui.Text(L("Katydid 会翻译台词，用每个人原来的嗓音说出来，保留配乐和音效。全部在这台电脑上完成。"), 14, Palette.Secondary));

    FrameworkElement Form()
    {
        System.Windows.Automation.AutomationProperties.SetName(source, L("粘贴视频链接，或拖入一个文件"));
        placeholder.IsHitTestVisible = false;
        placeholder.VerticalAlignment = VerticalAlignment.Center;
        source.TextChanged += (_, _) => { placeholder.Visibility = source.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed; Fail(null); };
        source.KeyDown += (_, e) => { if (e.Key == Key.Enter) { e.Handled = true; _ = Begin(); } };
        Ui.StyleField(source);
        var field = Ui.FieldFrame(new Grid { Children = { placeholder, source } }, source);
        var choose = Ui.Button(L("选择文件…"), ChooseFile, height: 40);
        choose.Margin = new Thickness(8, 0, 0, 0);
        var from = new DockPanel();
        DockPanel.SetDock(choose, Dock.Right);
        from.Children.Add(choose); from.Children.Add(field);

        var language = Line(L("配成"), Ui.Choice(Dubbing.Targets.Select(t => (t, Dubbing.TargetName(t))), target, v => { target = v; app.Settings.DubTarget = v; Save(); }));
        var how = Line(L("质量"), Ui.Segmented(new[] { "fast", "balanced", "cinema" }.Select(q => (q, Dubbing.QualityName(q))), quality, v => { quality = v; app.Settings.DubQuality = v; Save(); }));
        var kind = Line(L("格式"), Ui.Segmented(new[] { "mp4", "mkv" }.Select(f => (f, f.ToUpperInvariant())), format, v => { format = v; app.Settings.DubFormat = v; Save(); }));
        place.TextTrimming = TextTrimming.CharacterEllipsis;
        place.MaxWidth = 300;
        var where = Line(L("存到"), Ui.Row(10, place, Ui.Button(L("更改…"), ChooseFolder, height: 32)));
        return Ui.Card(Ui.Stack(14, from, language, Ui.Stack(6, how, hint), Ui.Stack(6, kind, formatHint), where, needs, problem, start,
            Ui.Helper(L("只给你有权使用的视频配音，也不要冒用别人的嗓音。结果会标明由 AI 配音。"))));
    }

    static FrameworkElement Line(string label, FrameworkElement control)
    {
        var text = Ui.Text(label, 14, Palette.Ink, wrap: false);
        text.VerticalAlignment = VerticalAlignment.Center;
        return Ui.Spread(text, control);
    }

    void Save() { app.Settings.Save(); Describe(); }

    void Describe()
    {
        hint.Text = Dubbing.QualityHint(quality);
        formatHint.Text = Dubbing.FormatHint(format);
        place.Text = FolderExportUi.ShortPath(folder);
        place.ToolTip = folder;
        var parts = new List<string>();
        if (app.Dubs.List?.Missing(target, quality) is > 0 and var bytes) parts.Add(LF("第一次会下载 %@ 的配音组件。", Dubbing.Size(bytes)));
        if (app.Sidecar.Status is { } status && !status.Profiles.Any(p => p.Selected && p.Installed)) parts.Add(L("还会下载 Katydid 本地 AI 的模型。"));
        needs.Text = string.Join(" ", parts);
        needs.Visibility = parts.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
    }

    void Fail(string? text)
    {
        problem.Text = text ?? "";
        problem.Visibility = text is null ? Visibility.Collapsed : Visibility.Visible;
    }

    void ChooseFile()
    {
        var types = string.Join(";", Dubbing.MediaExtensions.Select(e => "*." + e));
        var dialog = new Microsoft.Win32.OpenFileDialog { Title = L("选择文件…"), Filter = $"{L("视频和音频")}|{types}|{L("所有文件")}|*.*" };
        if (dialog.ShowDialog(this) == true) source.Text = dialog.FileName;
    }

    void ChooseFolder()
    {
        var dialog = new Microsoft.Win32.OpenFolderDialog { Title = L("配好音的视频存到哪里") };
        if (Directory.Exists(folder)) dialog.InitialDirectory = folder;
        if (dialog.ShowDialog(this) != true) return;
        folder = app.Settings.DubFolder = dialog.FolderName;
        Save();
    }

    async Task Begin()
    {
        if (!start.IsEnabled) return;
        if (Dubbing.Source(source.Text) is not { } from) { Fail(L("这不是视频链接，也不是这台电脑上的文件。")); return; }
        start.IsEnabled = false;
        try
        {
            var error = await app.Dubs.Start(from, target, quality, format, folder);
            if (error is null) source.Clear();
            Fail(error switch
            {
                null => null,
                "bad_source" => L("这不是视频链接，也不是这台电脑上的文件。"),
                "bad_output_dir" => Dubbing.Problem("output_failed"),
                _ => L("本地 AI 没有回应，过一会儿再试。"),
            });
            if (error is null && app.Listen.Listening) await app.Dubs.HoldForMeeting();
        }
        finally { start.IsEnabled = true; }
    }

    void RenderJobs()
    {
        var list = app.Dubs.List?.Jobs ?? [];
        var key = string.Join("|", list.Select(j => $"{j.Id} {j.State} {j.Stage} {j.Percent:0} {j.Error} {j.Title} {app.Dubs.Held(j.Id)}"));
        if (key == shown) return;
        shown = key;
        jobs.Children.Clear();
        foreach (var job in list)
        {
            var card = JobCard(job);
            card.Margin = new Thickness(0, jobs.Children.Count > 0 ? 10 : 0, 0, 0);
            jobs.Children.Add(card);
        }
    }

    FrameworkElement JobCard(DubJob job)
    {
        var title = Ui.Text(job.Title, 15, Palette.Ink, Palette.Strong, wrap: false);
        title.ToolTip = job.Title;
        var line = Ui.Text(Describe(job), 13, job.State == "failed" ? Palette.Danger : Palette.Secondary);
        var words = Ui.Stack(3, title, line);
        words.VerticalAlignment = VerticalAlignment.Center;
        var actions = new List<UIElement>();
        if (job.State == "done" && job.Output is { } file)
        {
            actions.Add(Ui.Button(L("播放"), () => Play(file), Ui.Kind.Primary, height: 32));
            actions.Add(Ui.IconButton(Icons.Folder, L("在文件资源管理器中显示"), () => FolderExportUi.Reveal(file), Palette.Body, 32));
        }
        if (job.Active) actions.Add(Ui.IconButton(Icons.Pause, L("暂停"), () => _ = app.Dubs.Pause(job.Id), Palette.Body, 32, fill: true));
        if (job.State == "paused") actions.Add(Ui.Button(L("继续"), () => _ = app.Dubs.Resume(job.Id), height: 32));
        if (job.State == "failed") actions.Add(Ui.Button(L("重试"), () => _ = app.Dubs.Resume(job.Id), height: 32));
        actions.Add(Ui.IconButton(Icons.Trash, L("移除"), () => Remove(job), Palette.Secondary, 32));
        var buttons = Ui.Row(6, [.. actions]);
        buttons.Margin = new Thickness(12, 0, 0, 0);
        var row = new DockPanel();
        DockPanel.SetDock(buttons, Dock.Right);
        row.Children.Add(buttons); row.Children.Add(words);
        if (job.State is "done" or "failed") return Ui.Card(row, new Thickness(16, 14, 12, 14));
        return Ui.Card(Ui.Stack(12, row, Bar(job.Percent / 100)), new Thickness(16, 14, 12, 16));
    }

    string Describe(DubJob job) => job.State switch
    {
        "done" => $"{Dubbing.TargetName(job.Target)} · {L("配音完成")}",
        "failed" => Dubbing.Problem(job.Error),
        "paused" => app.Dubs.Held(job.Id) ? L("会议期间暂停，结束后自动继续") : $"{L("已暂停")} · {job.Percent:0}%",
        "queued" => L("排队中"),
        _ => $"{Dubbing.StageName(job.Stage)} · {job.Percent:0}%",
    };

    static FrameworkElement Bar(double done)
    {
        done = Math.Clamp(done, 0, 1);
        var grid = new Grid { Height = 4 };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(done, GridUnitType.Star) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1 - done, GridUnitType.Star) });
        var track = new Border { Background = Palette.Toggle, CornerRadius = new CornerRadius(2) };
        Grid.SetColumnSpan(track, 2);
        grid.Children.Add(track);
        grid.Children.Add(new Border { Background = Palette.PrimaryFill, CornerRadius = new CornerRadius(2) });
        return grid;
    }

    void Remove(DubJob job)
    {
        if (job.State != "done" && !Dialogs.Confirm(this, L("移除这次配音？"), L("已经做好的部分会删掉，原视频不受影响。"), L("移除"), danger: true)) return;
        _ = app.Dubs.Remove(job.Id);
    }

    void Play(string file)
    {
        if (!File.Exists(file)) { Dialogs.Tell(this, L("找不到视频"), LF("%@ 已被移动或删除。", file)); return; }
        try { Process.Start(new ProcessStartInfo(file) { UseShellExecute = true }); }
        catch (Exception e) { Log.Debug($"dub: not opened {e.GetType().Name}"); FolderExportUi.Reveal(file); }
    }
}
