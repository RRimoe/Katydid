using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32;

namespace Katydid.App;

static class Install
{
    static string Programs => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs");
    public static string Folder => Path.Combine(Programs, "Katydid");
    public static string Exe => Path.Combine(Folder, "Katydid.exe");
    public static string SidecarExe => Path.Combine(Folder, "katydid-sidecar.exe");
    const string UninstallKeys = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\";
    const string UninstallKey = UninstallKeys + "Katydid";
    public const string Mutex = "com.rrimoe.katydid";

    static string LegacyFolder => Path.Combine(Programs, "Cicada");
    const string LegacyUninstallKey = UninstallKeys + "Cicada";
    const string LegacyMutex = "com.wquguru.cicada";
    const string LegacyPipe = "cicada";

    static string? Version(string key)
    {
        try { using var k = Registry.CurrentUser.OpenSubKey(key); return k?.GetValue("DisplayVersion") as string ?? "0"; }
        catch { return "0"; }
    }

    public static bool OnlyLegacy => !File.Exists(Exe) && Legacy;

    static bool Legacy => File.Exists(Path.Combine(LegacyFolder, "Cicada.exe")) || File.Exists(Path.Combine(LegacyFolder, "Katydid.exe"))
        ? SetupPlan.OursFromCicada(Version(LegacyUninstallKey), File.Exists(Path.Combine(LegacyFolder, "Katydid.exe")) || File.Exists(Path.Combine(LegacyFolder, "katydid-sidecar.exe")))
        : false;

    public static string? InstalledVersion() => File.Exists(Exe) ? Version(UninstallKey) : Legacy ? Version(LegacyUninstallKey) : null;

    public static bool? Listening()
    {
        var reply = DebugServer.Send("setup status") ?? (Legacy ? DebugServer.Send("setup status", LegacyPipe) : null);
        return reply is null ? null : reply.Contains("\"listening\":true");
    }

    static void QuitRunning()
    {
        QuitRunning(DebugServer.Pipe, Mutex);
        if (Legacy) QuitRunning(LegacyPipe, LegacyMutex);
    }

    static void QuitRunning(string pipe, string mutex)
    {
        if (DebugServer.Send("setup quit", pipe) is null && !Running(mutex)) return;
        using var m = new Mutex(false, mutex);
        try { if (!m.WaitOne(TimeSpan.FromSeconds(30))) throw new IOException("Katydid didn't quit"); }
        catch (AbandonedMutexException) { }
        m.ReleaseMutex();
        Log.Debug("setup: the running copy quit");
    }

    static bool RetireLegacy()
    {
        var autoStart = AutoStart.TakeOverLegacy();
        try { Registry.CurrentUser.DeleteSubKeyTree(LegacyUninstallKey, throwOnMissingSubKey: false); } catch { }
        try { Directory.Delete(LegacyFolder, recursive: true); } catch (Exception e) { Log.Debug($"setup: old folder not removed {e.GetType().Name}"); }
        Log.Debug("setup: the Cicada install is retired");
        return autoStart;
    }

    static bool Running(string mutex)
    {
        using var m = new Mutex(false, mutex);
        try { if (!m.WaitOne(0)) return true; }
        catch (AbandonedMutexException) { }
        m.ReleaseMutex();
        return false;
    }

    static void StopSidecar()
    {
        try
        {
            foreach (var p in Process.GetProcessesByName("katydid-sidecar"))
            {
                try { p.Kill(); p.WaitForExit(3000); } catch { }
                finally { p.Dispose(); }
            }
        }
        catch { }
    }

    public static void Run((bool StartMenu, bool AutoStart)? choices, Action<int> step)
    {
        var self = Environment.ProcessPath ?? throw new IOException("no exe path");
        Directory.CreateDirectory(Folder);
        var next = Exe + ".new";
        File.Copy(self, next, overwrite: true);
        var legacy = Legacy;
        QuitRunning();
        StopSidecar();
        for (int i = 0; ; i++)
        {
            try { File.Move(next, Exe, overwrite: true); break; }
            catch (IOException) when (i < 20) { Thread.Sleep(250); }
            catch (UnauthorizedAccessException) when (i < 20) { Thread.Sleep(250); }
        }
        var legacyAutoStart = legacy && RetireLegacy();
        var siblingSidecar = Path.Combine(Path.GetDirectoryName(self) ?? "", "katydid-sidecar.exe");
        if (File.Exists(siblingSidecar) && !SetupPlan.Same(siblingSidecar, SidecarExe))
        {
            try { File.Copy(siblingSidecar, SidecarExe, overwrite: true); }
            catch (Exception e) { Log.Debug($"setup: sidecar copy failed {e.GetType().Name}"); }
        }
        else if (!File.Exists(SidecarExe))
        {
            Bundled.ExtractSidecar(Folder);
        }
        step(1);
        var hadShortcut = Shortcuts(legacy).Any(File.Exists);
        if (choices?.StartMenu ?? hadShortcut) Shortcut(legacy); else foreach (var f in Shortcuts(legacy)) File.Delete(f);
        step(2);
        AutoStart.Set(Exe, choices?.AutoStart ?? (AutoStart.Enabled || legacyAutoStart));
        Register();
        step(3);
        Log.Debug($"setup: installed {Controller.Version}");
    }

    public static void Launch(string flag)
    {
        try { Process.Start(new ProcessStartInfo(Exe, flag) { UseShellExecute = false, WorkingDirectory = Folder }); }
        catch (Exception e) { Log.Debug($"setup: launch failed {e.GetType().Name}"); }
    }

    public static void Uninstall(bool keepRecords)
    {
        QuitRunning();
        StopSidecar();
        AutoStart.Set(Exe, false);
        foreach (var f in Shortcuts()) try { File.Delete(f); } catch { }
        try { Registry.CurrentUser.DeleteSubKeyTree(UninstallKey, throwOnMissingSubKey: false); } catch { }
        if (!keepRecords) try { Directory.Delete(Paths.Root, recursive: true); } catch (Exception e) { Log.Debug($"setup: records not removed {e.GetType().Name}"); }
        Log.Debug($"setup: uninstalled, records {(keepRecords ? "kept" : "removed")}");
    }

    public static void RemoveFolderLater()
    {
        if (!Directory.Exists(Folder)) return;
        var script = $"ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{Folder}\"";
        try
        {
            Process.Start(new ProcessStartInfo("cmd.exe", $"/d /c \"{script}\"")
            {
                UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = Path.GetTempPath(),
            });
        }
        catch (Exception e) { Log.Debug($"setup: folder removal failed {e.GetType().Name}"); }
    }

    static IEnumerable<string> Shortcuts(bool legacy = false)
    {
        var menu = Environment.GetFolderPath(Environment.SpecialFolder.Programs);
        return (legacy ? SetupPlan.ShortcutNames : [SetupPlan.DisplayName]).Select(n => Path.Combine(menu, n + ".lnk"));
    }

    static void Shortcut(bool legacy)
    {
        foreach (var f in Shortcuts(legacy)) File.Delete(f);
        var path = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Programs), SetupPlan.ShortcutName(Strings.Language) + ".lnk");
        var link = (IShellLinkW)new ShellLink();
        try
        {
            link.SetPath(Exe);
            link.SetWorkingDirectory(Folder);
            link.SetIconLocation(Exe, 0);
            link.SetDescription(SetupPlan.DisplayName);
            ((System.Runtime.InteropServices.ComTypes.IPersistFile)link).Save(path, true);
        }
        finally { Marshal.FinalReleaseComObject(link); }
    }

    static void Register()
    {
        using var k = Registry.CurrentUser.CreateSubKey(UninstallKey);
        k.SetValue("DisplayName", SetupPlan.DisplayName);
        k.SetValue("DisplayVersion", Controller.Version);
        k.SetValue("Publisher", "RRimoe");
        k.SetValue("DisplayIcon", $"{Exe},0");
        k.SetValue("InstallLocation", Folder);
        k.SetValue("UninstallString", $"\"{Exe}\" --uninstall");
        k.SetValue("QuietUninstallString", $"\"{Exe}\" --uninstall");
        k.SetValue("URLInfoAbout", "https://github.com/RRimoe/Katydid");
        k.SetValue("InstallDate", DateTime.Now.ToString("yyyyMMdd"));
        k.SetValue("EstimatedSize", (int)(new FileInfo(Exe).Length / 1024), RegistryValueKind.DWord);
        k.SetValue("NoModify", 1, RegistryValueKind.DWord);
        k.SetValue("NoRepair", 1, RegistryValueKind.DWord);
    }

    [ComImport, Guid("00021401-0000-0000-C000-000000000046")] class ShellLink { }

    [ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown), Guid("000214F9-0000-0000-C000-000000000046")]
    interface IShellLinkW
    {
        void GetPath([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder file, int size, IntPtr data, int flags);
        void GetIDList(out IntPtr list);
        void SetIDList(IntPtr list);
        void GetDescription([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder name, int size);
        void SetDescription([MarshalAs(UnmanagedType.LPWStr)] string name);
        void GetWorkingDirectory([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder dir, int size);
        void SetWorkingDirectory([MarshalAs(UnmanagedType.LPWStr)] string dir);
        void GetArguments([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder args, int size);
        void SetArguments([MarshalAs(UnmanagedType.LPWStr)] string args);
        void GetHotkey(out short key);
        void SetHotkey(short key);
        void GetShowCmd(out int cmd);
        void SetShowCmd(int cmd);
        void GetIconLocation([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder path, int size, out int index);
        void SetIconLocation([MarshalAs(UnmanagedType.LPWStr)] string path, int index);
        void SetRelativePath([MarshalAs(UnmanagedType.LPWStr)] string path, int reserved);
        void Resolve(IntPtr hwnd, int flags);
        void SetPath([MarshalAs(UnmanagedType.LPWStr)] string file);
    }
}
