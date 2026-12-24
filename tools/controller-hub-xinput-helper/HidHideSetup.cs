using System.Diagnostics;
using System.Security.Cryptography;
using System.Text.Json;

internal static class HidHideSetup
{
    private const string ExpectedSha256 = "f4bbbcb82e6258641b887c74bc81c4c5f66e4aa811808dfc304347687b7605f6";
    private const string ExpectedSigner = "Nefarius Software Solutions";

    public static void VerifyInstaller(string installerPath)
    {
        if (!File.Exists(installerPath))
            throw new FileNotFoundException("Der mitgelieferte HidHide-Installer fehlt.", installerPath);

        using (var stream = File.OpenRead(installerPath))
        {
            var actual = Convert.ToHexString(SHA256.HashData(stream)).ToLowerInvariant();
            if (!CryptographicOperations.FixedTimeEquals(
                    Convert.FromHexString(actual), Convert.FromHexString(ExpectedSha256)))
                throw new InvalidOperationException("Die SHA-256-Prüfung des HidHide-Installers ist fehlgeschlagen.");
        }

        VerifyAuthenticode(installerPath);
    }

    public static string Install(string installerPath)
    {
        var existingCli = TryFindCli();
        if (existingCli is not null)
            return "HidHide ist bereits installiert. Controller Hub verwendet die vorhandene Treiberinstallation.";

        VerifyInstaller(installerPath);

        var start = new ProcessStartInfo(installerPath)
        {
            UseShellExecute = false,
            CreateNoWindow = true
        };
        start.ArgumentList.Add("/exenoui");
        start.ArgumentList.Add("/qn");
        start.ArgumentList.Add("/norestart");

        using var process = Process.Start(start)
            ?? throw new InvalidOperationException("Der offizielle HidHide-Installer konnte nicht gestartet werden.");
        if (!process.WaitForExit(5 * 60 * 1000))
        {
            try { process.Kill(true); } catch { }
            throw new TimeoutException("Die HidHide-Installation hat das Zeitlimit überschritten.");
        }

        var exitCode = process.ExitCode;
        if (exitCode is not (0 or 3010 or 1641))
            throw new InvalidOperationException($"Der HidHide-Installer ist mit Exitcode {exitCode} fehlgeschlagen.");

        var cli = FindCli();
        if (!File.Exists(cli))
            throw new InvalidOperationException("HidHide wurde nicht vollständig installiert: HidHideCLI.exe fehlt.");

        if (exitCode is 3010 or 1641)
            return "HidHide wurde installiert. Windows benötigt einen Neustart, bevor der Filtertreiber verwendet werden kann.";

        Run(cli, "--cloak-state");
        return "HidHide wurde installiert und die CLI-Verbindung zum Treiber erfolgreich geprüft.";
    }

    private static void VerifyAuthenticode(string path)
    {
        var escaped = path.Replace("'", "''");
        var script = "$s = Get-AuthenticodeSignature -LiteralPath '" + escaped + "'; " +
                     "[pscustomobject]@{ Status = $s.Status.ToString(); Subject = $s.SignerCertificate.Subject } | ConvertTo-Json -Compress";
        var powershell = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.Windows),
            "System32", "WindowsPowerShell", "v1.0", "powershell.exe");
        if (!File.Exists(powershell))
            throw new InvalidOperationException("Windows PowerShell für die Signaturprüfung wurde nicht gefunden.");

        var start = new ProcessStartInfo(powershell)
        {
            UseShellExecute = false,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            CreateNoWindow = true
        };
        start.ArgumentList.Add("-NoProfile");
        start.ArgumentList.Add("-NonInteractive");
        start.ArgumentList.Add("-Command");
        start.ArgumentList.Add(script);
        using var process = Process.Start(start)
            ?? throw new InvalidOperationException("Die Signaturprüfung des HidHide-Installers konnte nicht gestartet werden.");
        var stdout = process.StandardOutput.ReadToEnd();
        var stderr = process.StandardError.ReadToEnd();
        process.WaitForExit();
        if (process.ExitCode != 0)
            throw new InvalidOperationException("Die Authenticode-Signatur konnte nicht geprüft werden: " + stderr.Trim());

        using var result = JsonDocument.Parse(stdout);
        var status = result.RootElement.GetProperty("Status").GetString();
        var subject = result.RootElement.GetProperty("Subject").GetString();
        if (!string.Equals(status, "Valid", StringComparison.OrdinalIgnoreCase) ||
            string.IsNullOrWhiteSpace(subject) ||
            !subject.Contains(ExpectedSigner, StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException(
                "Der HidHide-Installer hat keine gültige Authenticode-Signatur von Nefarius Software Solutions.");
    }

    private static string FindCli() =>
        TryFindCli() ?? throw new InvalidOperationException("HidHideCLI.exe wurde nach der Installation nicht gefunden.");

    private static string? TryFindCli()
    {
        var root = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
            "Nefarius Software Solutions", "HidHide");
        var candidates = new[]
        {
            Path.Combine(root, "HidHideCLI.exe"),
            Path.Combine(root, "x64", "HidHideCLI.exe")
        };
        return candidates.FirstOrDefault(File.Exists);
    }

    private static void Run(string executable, params string[] arguments)
    {
        var start = new ProcessStartInfo(executable)
        {
            UseShellExecute = false,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            CreateNoWindow = true
        };
        foreach (var argument in arguments) start.ArgumentList.Add(argument);
        using var process = Process.Start(start)
            ?? throw new InvalidOperationException("HidHideCLI konnte nicht gestartet werden.");
        var stdout = process.StandardOutput.ReadToEnd();
        var stderr = process.StandardError.ReadToEnd();
        process.WaitForExit();
        if (process.ExitCode != 0)
            throw new InvalidOperationException("HidHide-Treiberprüfung fehlgeschlagen: " +
                (string.IsNullOrWhiteSpace(stderr) ? stdout.Trim() : stderr.Trim()));
    }
}
