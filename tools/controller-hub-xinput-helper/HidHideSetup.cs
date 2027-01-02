using System.Diagnostics;
using System.Security.Cryptography;

internal static class HidHideSetup
{
    // The pinned SHA-256 identifies the exact vendor installer whose Authenticode
    // signature is checked in the Windows CI packaging step.
    private const string ExpectedSha256 = "f4bbbcb82e6258641b887c74bc81c4c5f66e4aa811808dfc304347687b7605f6";

    public static void VerifyInstaller(string installerPath)
    {
        if (!File.Exists(installerPath))
            throw new FileNotFoundException("Der mitgelieferte HidHide-Installer fehlt.", installerPath);

        // This command is also used by CI to verify the downloaded vendor
        // artifact before it is placed in Program Files. Hash verification does
        // not execute the file and must therefore accept a temporary workspace
        // path; the privileged Install path below independently enforces the
        // protected Program Files location and pins the file handle to launch.
        using var stream = new FileStream(
            installerPath, FileMode.Open, FileAccess.Read, FileShare.Read);
        VerifyInstaller(stream);
    }

    private static void VerifyInstaller(Stream stream)
    {
        stream.Position = 0;
        var actual = Convert.ToHexString(SHA256.HashData(stream)).ToLowerInvariant();
        if (!CryptographicOperations.FixedTimeEquals(
                Convert.FromHexString(actual), Convert.FromHexString(ExpectedSha256)))
            throw new InvalidOperationException("Die SHA-256-Prüfung des HidHide-Installers ist fehlgeschlagen.");
    }

    public static bool IsRebootRequired(int exitCode) => exitCode is 3010 or 1641;

    public static string Install(string installerPath)
    {
        var existingCli = TryFindCli();
        if (existingCli is not null)
        {
            // A CLI file alone does not prove that the kernel filter is
            // installed and responding. Probe the driver before reporting
            // success; never silently reinstall over a broken existing setup.
            Run(existingCli, "--cloak-state");
            return "HidHide ist bereits installiert und der Filtertreiber antwortet. Controller Hub verwendet die vorhandene Installation.";
        }

        // Keep the validated file object locked against replacement/deletion
        // from hash verification through process creation.
        using var installerGuard = HidHideMask.OpenProtectedProgramFilesExecutable(installerPath);
        VerifyInstaller(installerGuard);

        var installerDirectory = Path.GetDirectoryName(Path.GetFullPath(installerPath))
            ?? throw new InvalidOperationException("HidHide-Installer-Verzeichnis konnte nicht aufgelöst werden.");
        var start = new ProcessStartInfo(installerPath)
        {
            WorkingDirectory = installerDirectory,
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

        // Reboot-required is a successful installer outcome. The CLI or
        // filter service may not be visible until Windows has restarted.
        if (IsRebootRequired(exitCode))
            return "HidHide wurde installiert. Windows benötigt einen Neustart, bevor der Filtertreiber verwendet werden kann.";

        var cli = FindCli();
        if (!File.Exists(cli))
            throw new InvalidOperationException("HidHide wurde nicht vollständig installiert: HidHideCLI.exe fehlt.");

        Run(cli, "--cloak-state");
        return "HidHide wurde installiert und die CLI-Verbindung zum Treiber erfolgreich geprüft.";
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
        // HidHideCLI is started elevated. Validate the executable and every parent
        // directory immediately before Process.Start; Program Files location alone
        // is not a trust decision.
        using var executableGuard = HidHideMask.OpenProtectedProgramFilesExecutable(executable);
        var executableDirectory = Path.GetDirectoryName(Path.GetFullPath(executable))
            ?? throw new InvalidOperationException("HidHideCLI-Verzeichnis konnte nicht aufgelöst werden.");
        var start = new ProcessStartInfo(executable)
        {
            WorkingDirectory = executableDirectory,
            UseShellExecute = false,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            CreateNoWindow = true
        };
        foreach (var argument in arguments) start.ArgumentList.Add(argument);
        using var process = Process.Start(start)
            ?? throw new InvalidOperationException("HidHideCLI konnte nicht gestartet werden.");
        var stdoutTask = process.StandardOutput.ReadToEndAsync();
        var stderrTask = process.StandardError.ReadToEndAsync();
        if (!process.WaitForExit(15000))
        {
            try { process.Kill(true); } catch { }
            throw new TimeoutException("HidHideCLI hat bei der Treiberprüfung nach 15 Sekunden nicht geantwortet.");
        }
        var stdout = stdoutTask.GetAwaiter().GetResult();
        var stderr = stderrTask.GetAwaiter().GetResult();
        if (process.ExitCode != 0)
            throw new InvalidOperationException("HidHide-Treiberprüfung fehlgeschlagen: " +
                (string.IsNullOrWhiteSpace(stderr) ? stdout.Trim() : stderr.Trim()));
    }
}
