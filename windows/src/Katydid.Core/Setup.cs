namespace Katydid;

public static class SetupPlan
{
    public enum Step
    {
        Run,
        Install,
        Upgrade,
        Open,
    }

    public static Step Decide(bool dev, string running, string installed, string? installedVersion, string version, bool onlyLegacy = false)
    {
        if (dev || Same(running, installed)) return Step.Run;
        if (installedVersion is null) return Step.Install;
        return onlyLegacy || UpdateChecker.IsNewer(version, installedVersion) ? Step.Upgrade : Step.Open;
    }

    public static bool OursFromCicada(string? version, bool katydidFiles) => katydidFiles || version is { } v && v.StartsWith("0.");

    public static bool Same(string a, string b)
    {
        try { return string.Equals(Path.GetFullPath(a).TrimEnd('\\', '/'), Path.GetFullPath(b).TrimEnd('\\', '/'), StringComparison.OrdinalIgnoreCase); }
        catch { return false; }
    }

    public static string ShortcutName(string language) => "Katydid";
    public static readonly string[] ShortcutNames = ["Katydid", "知了", "Cicada"];
    public const string DisplayName = "Katydid";
}
