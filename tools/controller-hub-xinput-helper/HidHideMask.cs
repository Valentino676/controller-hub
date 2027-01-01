using System.Diagnostics;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text.Json;
using System.Text.RegularExpressions;

internal static class HidHideMask
{
    private const uint CrSuccess = 0;
    private const uint DnPresent = 0x00000002;

    [System.Runtime.InteropServices.DllImport("cfgmgr32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode, ExactSpelling = true)]
    private static extern uint CM_Locate_DevNodeW(out uint deviceInstance, string deviceId, uint flags);

    [System.Runtime.InteropServices.DllImport("cfgmgr32.dll", ExactSpelling = true)]
    private static extern uint CM_Get_DevNode_Status(out uint status, out uint problem, uint deviceInstance, uint flags);

    private static bool IsDevicePresent(string instanceId)
    {
        var locate = CM_Locate_DevNodeW(out var devInst, instanceId, 0);
        if (locate != CrSuccess) return false;
        return CM_Get_DevNode_Status(out var status, out _, devInst, 0) == CrSuccess &&
               (status & DnPresent) != 0;
    }

    // Composite rights such as Modify and FullControl include read bits too.
    // Testing an ACE with "& FullControl" therefore misclassifies read-only grants.
    private const FileSystemRights UntrustedWriteRights =
        FileSystemRights.WriteData |
        FileSystemRights.AppendData |
        FileSystemRights.WriteExtendedAttributes |
        FileSystemRights.WriteAttributes |
        FileSystemRights.Delete |
        FileSystemRights.DeleteSubdirectoriesAndFiles |
        FileSystemRights.ChangePermissions |
        FileSystemRights.TakeOwnership;

    private static bool HasWritePermissions(FileSystemRights rights) =>
        (rights & UntrustedWriteRights) != 0;

    private static bool HasUntrustedWriteAce(IEnumerable<FileSystemAccessRule> rules)
    {
        var trustedWriters = new HashSet<SecurityIdentifier>
        {
            new(WellKnownSidType.BuiltinAdministratorsSid, null),
            new(WellKnownSidType.LocalSystemSid, null),
            new SecurityIdentifier("S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464")
        };
        return rules.Any(rule =>
            rule.AccessControlType == AccessControlType.Allow &&
            rule.IdentityReference is SecurityIdentifier sid &&
            !trustedWriters.Contains(sid) &&
            HasWritePermissions(rule.FileSystemRights));
    }

    public static bool SelfTestRecoveryAclRejectsUntrustedWriters()
    {
        var users = new SecurityIdentifier(WellKnownSidType.BuiltinUsersSid, null);
        var admins = new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null);
        var userWrite = new FileSystemAccessRule(users, FileSystemRights.WriteData,
            AccessControlType.Allow);
        var userRead = new FileSystemAccessRule(users, FileSystemRights.ReadAndExecute,
            AccessControlType.Allow);
        var adminWrite = new FileSystemAccessRule(admins, FileSystemRights.FullControl,
            AccessControlType.Allow);
        return HasUntrustedWriteAce(new[] { userWrite }) &&
            !HasUntrustedWriteAce(new[] { userRead, adminWrite });
    }

    public static bool SelfTestRecoveryDirectoryAclUsesRealWindowsAcl()
    {
        var directory = Path.Combine(
            Path.GetTempPath(),
            "controller-hub-real-recovery-acl-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(directory);
        try
        {
            var administrators = new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null);
            var system = new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null);
            var users = new SecurityIdentifier(WellKnownSidType.BuiltinUsersSid, null);
            var security = new DirectorySecurity();
            security.SetAccessRuleProtection(isProtected: true, preserveInheritance: false);
            security.SetOwner(administrators);
            security.AddAccessRule(new FileSystemAccessRule(
                administrators, FileSystemRights.FullControl,
                InheritanceFlags.ContainerInherit | InheritanceFlags.ObjectInherit,
                PropagationFlags.None, AccessControlType.Allow));
            security.AddAccessRule(new FileSystemAccessRule(
                system, FileSystemRights.FullControl,
                InheritanceFlags.ContainerInherit | InheritanceFlags.ObjectInherit,
                PropagationFlags.None, AccessControlType.Allow));
            security.AddAccessRule(new FileSystemAccessRule(
                users, FileSystemRights.WriteData, AccessControlType.Allow));
            new DirectoryInfo(directory).SetAccessControl(security);

            var rejectedUntrustedWriter = false;
            try
            {
                EnsureRecoveryDirectoryIsProtected(directory);
            }
            catch (InvalidOperationException)
            {
                rejectedUntrustedWriter = true;
            }
            if (!rejectedUntrustedWriter) return false;

            security.RemoveAccessRuleAll(new FileSystemAccessRule(
                users, FileSystemRights.WriteData, AccessControlType.Allow));
            security.AddAccessRule(new FileSystemAccessRule(
                users, FileSystemRights.ReadAndExecute, AccessControlType.Allow));
            new DirectoryInfo(directory).SetAccessControl(security);

            EnsureRecoveryDirectoryIsProtected(directory);
            return true;
        }
        catch
        {
            // A runner that cannot create and read back a real protected ACL
            // must fail this integration test rather than silently skip it.
            return false;
        }
        finally
        {
            try { Directory.Delete(directory, recursive: true); } catch { }
        }
    }

    private static bool IsTrustedInstallOwner(SecurityIdentifier owner)
    {
        var administrators = new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null);
        var system = new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null);
        var trustedInstaller = new SecurityIdentifier("S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464");
        return owner.Equals(administrators) || owner.Equals(system) || owner.Equals(trustedInstaller);
    }

    public static bool SelfTestInstallOwnerValidationRejectsUntrustedOwners()
    {
        var user = new SecurityIdentifier("S-1-5-21-1-2-3-1001");
        return !IsTrustedInstallOwner(user) &&
            IsTrustedInstallOwner(new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null)) &&
            IsTrustedInstallOwner(new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null)) &&
            IsTrustedInstallOwner(new SecurityIdentifier("S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464"));
    }

    public static bool SelfTestWritePermissionMaskIgnoresReadOnlyRights() =>
        !HasWritePermissions(FileSystemRights.Read) &&
        !HasWritePermissions(FileSystemRights.ReadAndExecute) &&
        HasWritePermissions(FileSystemRights.WriteData) &&
        HasWritePermissions(FileSystemRights.Delete) &&
        HasWritePermissions(FileSystemRights.ChangePermissions) &&
        HasWritePermissions(FileSystemRights.TakeOwnership);

    private const int MaxRecoveryStateBytes = 64 * 1024;
    private const int MaxRecoveryDevicePaths = 16;
    private sealed record MaskState(string[] AddedDevicePaths, string AppPath, bool AddedApp, bool EnabledCloak)
    {
        // Persist every affected device node, not only entries newly added to
        // HidHide. A pre-existing user mask still needs a PnP refresh when the
        // temporary Controller Hub application exceptions are removed.
        public string[] RestartDevicePaths { get; init; } = Array.Empty<string>();
        // The elevated helper is the process that opens the hidden physical HID
        // device through HIDMaestro. It must be allow-listed independently from
        // the unelevated UI process. Null keeps older recovery journals readable.
        public string? HelperPath { get; init; }
        public bool AddedHelperApp { get; init; }
    }

    private static string ExpectedRecoveryStatePath() =>
        Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData),
            "ControllerHub", "Recovery", "hidhide-mask-state.json");

    private static void EnsureExpectedRecoveryStatePath(string statePath)
    {
        if (!Path.IsPathFullyQualified(statePath) ||
            !string.Equals(
                Path.GetFullPath(statePath),
                Path.GetFullPath(ExpectedRecoveryStatePath()),
                StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException(
                "HidHide-Recovery-Pfad liegt nicht im geschützten Controller-Hub-ProgramData-Verzeichnis.");
    }

    private static void EnsureRecoveryDirectoryIsProtected(string directory)
    {
        if (!Directory.Exists(directory))
            throw new InvalidOperationException("Das geschützte HidHide-Recovery-Verzeichnis fehlt.");
        if ((File.GetAttributes(directory) & FileAttributes.ReparsePoint) != 0)
            throw new InvalidOperationException("HidHide-Recovery-Verzeichnis darf kein Junction- oder Symlink-Ziel sein.");

        var security = new DirectoryInfo(directory)
            .GetAccessControl(AccessControlSections.Access | AccessControlSections.Owner);
        if (!security.AreAccessRulesProtected)
            throw new InvalidOperationException("HidHide-Recovery-Verzeichnis besitzt keine geschützte ACL.");

        var owner = security.GetOwner(typeof(SecurityIdentifier)) as SecurityIdentifier;
        var administrators = new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null);
        if (owner is null || !owner.Equals(administrators))
            throw new InvalidOperationException("HidHide-Recovery-Verzeichnis gehört nicht der lokalen Administratorgruppe.");

        var rules = security.GetAccessRules(true, true, typeof(SecurityIdentifier))
            .Cast<FileSystemAccessRule>();
        if (HasUntrustedWriteAce(rules))
            throw new InvalidOperationException(
                "HidHide-Recovery-Verzeichnis erlaubt einem normalen Benutzer Schreibzugriff.");
    }

    public static bool SelfTestRejectsOversizedRecoveryState()
    {
        try
        {
            ParseRecoveryState(new string('x', MaxRecoveryStateBytes + 1));
            return false;
        }
        catch (InvalidOperationException)
        {
            return true;
        }
    }

    public static bool SelfTestRejectsUnprotectedAppPath()
    {
        try
        {
            var currentPath = Process.GetCurrentProcess().MainModule?.FileName
                ?? throw new InvalidOperationException("Current process path is unavailable.");
            EnsureControllerHubAppPathIsProtected(currentPath);
            return false;
        }
        catch (InvalidOperationException)
        {
            return true;
        }
    }

    public static bool SelfTestRejectsUnprotectedInstallerPath()
    {
        var path = Path.Combine(Path.GetTempPath(), "controller-hub-untrusted-installer-" + Guid.NewGuid().ToString("N") + ".exe");
        try
        {
            File.WriteAllBytes(path, new byte[] { 0x4d, 0x5a });
            try
            {
                using var guard = OpenProtectedProgramFilesExecutable(path);
                return false;
            }
            catch (InvalidOperationException)
            {
                return true;
            }
        }
        finally
        {
            try { File.Delete(path); } catch { }
        }
    }

    public static bool SelfTestReadHandleBlocksWriteDeleteAndRename()
    {
        var root = Path.Combine(Path.GetTempPath(), "controller-hub-file-share-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        var path = Path.Combine(root, "guarded.bin");
        var renamed = Path.Combine(root, "renamed.bin");
        try
        {
            File.WriteAllBytes(path, new byte[] { 0x43, 0x48, 0x55, 0x42 });
            using (var handle = CreateFileW(
                path, 0x80000000, 0x00000001, IntPtr.Zero, 3, 0x00200000, IntPtr.Zero))
            {
                if (handle.IsInvalid) return false;
                using var guard = new FileStream(handle, FileAccess.Read, 4096, isAsync: false);

                var writeBlocked = false;
                try
                {
                    using var writer = new FileStream(path, FileMode.Open, FileAccess.Write, FileShare.ReadWrite | FileShare.Delete);
                }
                catch (IOException) { writeBlocked = true; }
                catch (UnauthorizedAccessException) { writeBlocked = true; }

                var deleteBlocked = false;
                try { File.Delete(path); }
                catch (IOException) { deleteBlocked = true; }
                catch (UnauthorizedAccessException) { deleteBlocked = true; }

                var renameBlocked = false;
                try { File.Move(path, renamed); }
                catch (IOException) { renameBlocked = true; }
                catch (UnauthorizedAccessException) { renameBlocked = true; }

                if (!writeBlocked || !deleteBlocked || !renameBlocked || !File.Exists(path) || File.Exists(renamed))
                    return false;
            }

            File.Move(path, renamed);
            return File.Exists(renamed);
        }
        finally
        {
            try { Directory.Delete(root, recursive: true); } catch { }
        }
    }

    public static bool SelfTestPinnedExecutableCanStart()
    {
        var root = Path.Combine(Path.GetTempPath(), "controller-hub-pinned-launch-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        var executable = Path.Combine(root, "cmd.exe");
        try
        {
            var systemCommandProcessor = Path.Combine(Environment.SystemDirectory, "cmd.exe");
            File.Copy(systemCommandProcessor, executable);
            using var handle = CreateFileW(
                executable, 0x80000000, 0x00000001, IntPtr.Zero, 3, 0x00200000, IntPtr.Zero);
            if (handle.IsInvalid) return false;
            using var guard = new FileStream(handle, FileAccess.Read, 4096, isAsync: false);

            using var process = Process.Start(new ProcessStartInfo
            {
                FileName = executable,
                Arguments = "/d /c exit 0",
                UseShellExecute = false,
                CreateNoWindow = true,
                WorkingDirectory = root
            });
            return process is not null && process.WaitForExit(15000) && process.ExitCode == 0;
        }
        catch
        {
            return false;
        }
        finally
        {
            try { Directory.Delete(root, recursive: true); } catch { }
        }
    }

    public static bool SelfTestPinnedDirectoryChainBlocksCrossProcessSwap()
    {
        var root = Path.Combine(
            Path.GetTempPath(), "controller-hub-directory-chain-" + Guid.NewGuid().ToString("N"));
        var installDirectory = Path.Combine(root, "install");
        var movedDirectory = Path.Combine(root, "moved-install");
        var attackerDirectory = Path.Combine(root, "attacker");
        var executable = Path.Combine(installDirectory, "pinned.exe");
        Directory.CreateDirectory(installDirectory);
        Directory.CreateDirectory(attackerDirectory);
        File.Copy(Path.Combine(Environment.SystemDirectory, "cmd.exe"), executable);
        File.WriteAllText(Path.Combine(attackerDirectory, "attacker.txt"), "replacement-target");

        var directoryHandles = new List<Microsoft.Win32.SafeHandles.SafeFileHandle>();
        try
        {
            directoryHandles = OpenProtectedDirectoryChain(installDirectory, root);
            var currentExecutable = Environment.ProcessPath
                ?? throw new InvalidOperationException("Current process path is unavailable.");
            using var child = new Process();
            child.StartInfo = new ProcessStartInfo(currentExecutable)
            {
                UseShellExecute = false,
                CreateNoWindow = true,
                WorkingDirectory = root
            };
            if (string.Equals(
                    Path.GetFileNameWithoutExtension(currentExecutable),
                    "dotnet",
                    StringComparison.OrdinalIgnoreCase))
            {
                var helperAssembly = Path.Combine(AppContext.BaseDirectory, "ControllerHubInputBridge.dll");
                if (!File.Exists(helperAssembly)) return false;
                child.StartInfo.ArgumentList.Add(helperAssembly);
            }
            child.StartInfo.ArgumentList.Add("--directory-swap-attack-client");
            child.StartInfo.ArgumentList.Add(installDirectory);
            child.StartInfo.ArgumentList.Add(movedDirectory);
            child.StartInfo.ArgumentList.Add(attackerDirectory);
            if (!child.Start()) return false;
            if (!child.WaitForExit(15000))
            {
                try { child.Kill(entireProcessTree: true); } catch { }
                return false;
            }

            var passed = child.ExitCode == 0 &&
                Directory.Exists(installDirectory) &&
                !Directory.Exists(movedDirectory) &&
                File.Exists(executable) &&
                File.Exists(Path.Combine(attackerDirectory, "attacker.txt"));
            if (!passed)
                Console.Error.WriteLine(
                    "DIRECTORY_CHAIN_PIN_TEST state: childExit=" + child.ExitCode +
                    "; installExists=" + Directory.Exists(installDirectory) +
                    "; movedExists=" + Directory.Exists(movedDirectory) +
                    "; executableExists=" + File.Exists(executable));
            return passed;
        }
        catch (Exception error)
        {
            Console.Error.WriteLine(
                "DIRECTORY_CHAIN_PIN_TEST exception: " + error.GetType().Name + ": " + error.Message);
            return false;
        }
        finally
        {
            foreach (var directoryHandle in directoryHandles)
                directoryHandle.Dispose();
            try { Directory.Delete(root, recursive: true); } catch { }
        }
    }

    public static bool SelfTestRejectsRecoveryJunction()
    {
        var root = Path.Combine(Path.GetTempPath(), "controller-hub-recovery-junction-" + Guid.NewGuid().ToString("N"));
        var target = Path.Combine(root, "target");
        var junction = Path.Combine(root, "junction");
        var marker = Path.Combine(target, "must-survive-junction-cleanup.txt");
        Directory.CreateDirectory(root);
        Directory.CreateDirectory(target);
        File.WriteAllText(marker, "target-preserved");
        try
        {
            using var createJunction = Process.Start(new ProcessStartInfo
            {
                FileName = Environment.GetEnvironmentVariable("ComSpec") ?? "cmd.exe",
                Arguments = "/d /c mklink /J \"" + junction + "\" \"" + target + "\"",
                UseShellExecute = false,
                CreateNoWindow = true
            }) ?? throw new InvalidOperationException("Junction-Testprozess konnte nicht gestartet werden.");
            if (!createJunction.WaitForExit(10000) || createJunction.ExitCode != 0 ||
                !Directory.Exists(junction) ||
                (File.GetAttributes(junction) & FileAttributes.ReparsePoint) == 0)
                return false;

            var rejected = false;
            try
            {
                EnsureRecoveryDirectoryIsProtected(junction);
            }
            catch (InvalidOperationException)
            {
                rejected = true;
            }
            if (!rejected) return false;

            // Removing a rejected junction must remove only the link itself.
            // Its target and contents must remain untouched.
            Directory.Delete(junction);
            return !Directory.Exists(junction) &&
                Directory.Exists(target) &&
                File.Exists(marker) &&
                File.ReadAllText(marker) == "target-preserved";
        }
        finally
        {
            try { if (Directory.Exists(junction)) Directory.Delete(junction); } catch { }
            try { Directory.Delete(root, recursive: true); } catch { }
        }
    }

    public static bool SelfTestRejectsUnprotectedRecoveryDirectory()
    {
        var directory = Path.Combine(
            Path.GetTempPath(),
            "controller-hub-unprotected-recovery-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(directory);
        try
        {
            try
            {
                EnsureRecoveryDirectoryIsProtected(directory);
                return false;
            }
            catch (InvalidOperationException)
            {
                return true;
            }
        }
        finally
        {
            try { Directory.Delete(directory, recursive: true); } catch { }
        }
    }

    // Windows may report executable paths in extended-length form (\\?\\C:\\...).
    // Normalize that prefix before comparing with ordinary Known Folder paths.
    // UNC paths retain their UNC semantics after removing the extended prefix.
    private static string NormalizeWindowsPath(string path)
    {
        var fullPath = Path.GetFullPath(path);
        if (fullPath.StartsWith(@"\\?\UNC\", StringComparison.OrdinalIgnoreCase))
            return @"\\" + fullPath.Substring(8);
        if (fullPath.StartsWith(@"\\?\", StringComparison.OrdinalIgnoreCase))
            return fullPath.Substring(4);
        return fullPath;
    }

    private static bool IsPathWithinDirectory(string path, string directory)
    {
        var normalizedPath = NormalizeWindowsPath(path);
        var normalizedDirectory = NormalizeWindowsPath(directory)
            .TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
        return normalizedPath.StartsWith(
            normalizedDirectory + Path.DirectorySeparatorChar,
            StringComparison.OrdinalIgnoreCase);
    }

    public static bool SelfTestExtendedLengthProgramFilesPathIsAccepted()
    {
        const string ordinary = @"C:\Program Files\Controller Hub Dev\Controller Hub.exe";
        const string extended = @"\\?\C:\Program Files\Controller Hub Dev\Controller Hub.exe";
        return IsPathWithinDirectory(extended, @"C:\Program Files") &&
            IsPathWithinDirectory(ordinary, @"C:\Program Files") &&
            !IsPathWithinDirectory(extended, @"C:\Program Files (x86)");
    }

    private static string[] GetProgramFilesInstallRoots() =>
        new[]
        {
            // SpecialFolder values resolve through Windows Known Folders. Never
            // trust ProgramFiles* environment variables inherited from a caller.
            Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
            Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86)
        }
        .Where(path => !string.IsNullOrWhiteSpace(path) && Path.IsPathFullyQualified(path))
        .Select(path => NormalizeWindowsPath(path))
        .Where(Directory.Exists)
        .Distinct(StringComparer.OrdinalIgnoreCase)
        .ToArray();

    private static bool IsExpectedControllerHubAppPath(
        string appPath,
        IEnumerable<string> installRoots)
    {
        var normalizedPath = NormalizeWindowsPath(appPath);
        foreach (var root in installRoots)
        {
            foreach (var productDirectory in new[] { "Controller Hub", "Controller Hub Dev" })
            {
                var expectedPath = NormalizeWindowsPath(
                    Path.Combine(root, productDirectory, "Controller Hub.exe"));
                if (string.Equals(
                    normalizedPath,
                    expectedPath,
                    StringComparison.OrdinalIgnoreCase))
                    return true;
            }
        }

        return false;
    }

    public static bool SelfTestAppInstallIdentityRequiresExactStableOrDevExecutable()
    {
        const string programFiles = @"C:\Program Files";
        return
            IsExpectedControllerHubAppPath(
                @"C:\Program Files\Controller Hub\Controller Hub.exe",
                new[] { programFiles }) &&
            IsExpectedControllerHubAppPath(
                @"C:\Program Files\Controller Hub Dev\Controller Hub.exe",
                new[] { programFiles }) &&
            !IsExpectedControllerHubAppPath(
                @"C:\Program Files\Other Product\Controller Hub.exe",
                new[] { programFiles }) &&
            !IsExpectedControllerHubAppPath(
                @"C:\Program Files\Controller Hub\Controller Hub.exe.backup",
                new[] { programFiles }) &&
            !IsExpectedControllerHubAppPath(
                @"C:\Program Files\Controller Hub Dev\Nested\Controller Hub.exe",
                new[] { programFiles }) &&
            !IsExpectedControllerHubAppPath(
                @"C:\Program Files\Controller Hub Dev\Controller Hub Dev.exe",
                new[] { programFiles });
    }

    public static void EnsureControllerHubAppPathIsProtected(string appPath)
    {
        if (!Path.IsPathFullyQualified(appPath) || !File.Exists(appPath))
            throw new InvalidOperationException("Controller-Hub-Anwendungspfad ist ungültig.");

        var installRoots = GetProgramFilesInstallRoots();
        if (!IsExpectedControllerHubAppPath(appPath, installRoots))
        {
            var fullPath = NormalizeWindowsPath(appPath);
            var roots = installRoots.Length == 0 ? "<keine>" : string.Join("; ", installRoots);
            throw new InvalidOperationException(
                "Erhöhte Controller-Hub-Funktionen benötigen exakt 'Controller Hub\\Controller Hub.exe' " +
                "oder 'Controller Hub Dev\\Controller Hub.exe' direkt unter Program Files. " +
                $"Diagnose: übergebener Anwendungspfad='{fullPath}'; erkannte Program-Files-Wurzeln='{roots}'.");
        }

        // After the exact channel/product identity check, retain the complete
        // existing ACL, reparse-point and parent-directory validation.
        EnsureProtectedProgramFilesExecutable(appPath);
    }

    private sealed class ProtectedExecutableFileStream : FileStream
    {
        private readonly Microsoft.Win32.SafeHandles.SafeFileHandle[] _directoryHandles;

        public ProtectedExecutableFileStream(
            Microsoft.Win32.SafeHandles.SafeFileHandle fileHandle,
            IEnumerable<Microsoft.Win32.SafeHandles.SafeFileHandle> directoryHandles)
            : base(fileHandle, FileAccess.Read, 4096, isAsync: false)
        {
            _directoryHandles = directoryHandles.ToArray();
        }

        protected override void Dispose(bool disposing)
        {
            try
            {
                base.Dispose(disposing);
            }
            finally
            {
                if (disposing)
                    foreach (var directoryHandle in _directoryHandles)
                        directoryHandle.Dispose();
            }
        }
    }

    // Pin each directory from the Program Files install root to the executable
    // directory. The handles deny delete sharing, so a concurrent rename or
    // junction replacement cannot redirect the path between validation and
    // Process.Start. FILE_FLAG_OPEN_REPARSE_POINT makes each component itself
    // inspectable instead of silently following a reparse point.
    private static List<Microsoft.Win32.SafeHandles.SafeFileHandle> OpenProtectedDirectoryChain(
        string directoryPath, string installRoot)
    {
        static string Canonical(string path) =>
            NormalizeWindowsPath(path).TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);

        var root = Canonical(installRoot);
        var current = Canonical(directoryPath);
        if (!string.Equals(current, root, StringComparison.OrdinalIgnoreCase) &&
            !IsPathWithinDirectory(current, root))
            throw new InvalidOperationException("Installationsverzeichnis liegt außerhalb der geschützten Program-Files-Wurzel.");

        var paths = new List<string>();
        while (true)
        {
            paths.Add(current);
            if (string.Equals(current, root, StringComparison.OrdinalIgnoreCase))
                break;
            var parent = Directory.GetParent(current)?.FullName;
            if (string.IsNullOrWhiteSpace(parent))
                throw new InvalidOperationException("Geschützte Verzeichnis-Kette konnte nicht bis zur Program-Files-Wurzel geprüft werden.");
            current = Canonical(parent);
        }
        paths.Reverse();

        var handles = new List<Microsoft.Win32.SafeHandles.SafeFileHandle>();
        try
        {
            foreach (var path in paths)
            {
                // FILE_READ_ATTRIBUTES; share read only so rename, delete,
                // and child-entry mutation requests cannot pass this handle.
                // Open the directory itself without following a final reparse point.
                var directoryHandle = CreateFileW(
                    path, 0x00000080, 0x00000001, IntPtr.Zero, 3, 0x02200000, IntPtr.Zero);
                if (directoryHandle.IsInvalid)
                {
                    var error = System.Runtime.InteropServices.Marshal.GetLastWin32Error();
                    directoryHandle.Dispose();
                    throw new System.ComponentModel.Win32Exception(
                        error, "Geschützter Installationsordner konnte nicht gegen Umbenennen gepinnt werden: " + path);
                }

                try
                {
                    if (!GetFileInformationByHandleEx(
                            directoryHandle, 9, out var attributes,
                            (uint)System.Runtime.InteropServices.Marshal.SizeOf<FileAttributeTagInfo>()))
                        throw new System.ComponentModel.Win32Exception(
                            System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                            "Installationsordner-Metadaten konnten nicht über den Windows-Handle gelesen werden.");
                    if ((attributes.FileAttributes & 0x00000400) != 0)
                        throw new InvalidOperationException("Installationsordner darf kein Reparse-Point sein: " + path);

                    var finalPath = GetFinalPathFromHandle(directoryHandle);
                    if (!string.Equals(Canonical(finalPath), path, StringComparison.OrdinalIgnoreCase))
                        throw new InvalidOperationException("Installationsordner-Handle verweist auf einen anderen Pfad: " + path);
                    handles.Add(directoryHandle);
                }
                catch
                {
                    directoryHandle.Dispose();
                    throw;
                }
            }
            return handles;
        }
        catch
        {
            foreach (var directoryHandle in handles)
                directoryHandle.Dispose();
            throw;
        }
    }

    // Keep the executable and every directory in its validated path pinned
    // until Process.Start returns. A file handle alone does not pin its parents.
    public static FileStream OpenProtectedProgramFilesExecutable(string executablePath)
    {
        EnsureProtectedProgramFilesExecutable(executablePath);
        var fullPath = Path.GetFullPath(executablePath);
        var installRoot = GetProgramFilesInstallRoots()
            .FirstOrDefault(root => IsPathWithinDirectory(fullPath, root))
            ?? throw new InvalidOperationException("Program-Files-Installationswurzel konnte nicht sicher bestimmt werden.");
        var directoryHandles = OpenProtectedDirectoryChain(
            Path.GetDirectoryName(fullPath)
                ?? throw new InvalidOperationException("Programmdatei besitzt kein übergeordnetes Verzeichnis."),
            installRoot);
        Microsoft.Win32.SafeHandles.SafeFileHandle? handle = null;
        try
        {
            // Revalidate after the directory handles are held. Their no-delete
            // sharing prevents an attacker from swapping any checked component.
            EnsureProtectedProgramFilesExecutable(fullPath);
            handle = CreateFileW(
                fullPath, 0x80000000, 0x00000001, IntPtr.Zero, 3, 0x00200000, IntPtr.Zero);
            if (handle.IsInvalid)
                throw new System.ComponentModel.Win32Exception(
                    System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                    "Geschützter Programmdatei-Handle konnte nicht exklusiv geöffnet werden.");

            if (!GetFileInformationByHandleEx(
                    handle, 9, out var attributes,
                    (uint)System.Runtime.InteropServices.Marshal.SizeOf<FileAttributeTagInfo>()))
                throw new System.ComponentModel.Win32Exception(
                    System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                    "Programmdatei-Metadaten konnten nicht über den geöffneten Windows-Handle gelesen werden.");

            if ((attributes.FileAttributes & 0x00000400) != 0)
                throw new InvalidOperationException("Erhöht gestartete Programmdateien dürfen keine Reparse-Points sein.");

            var finalPath = GetFinalPathFromHandle(handle);
            if (!string.Equals(
                    NormalizeWindowsPath(finalPath).TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar),
                    NormalizeWindowsPath(fullPath).TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar),
                    StringComparison.OrdinalIgnoreCase))
                throw new InvalidOperationException("Der geöffnete Programmdatei-Handle verweist nicht auf den zuvor geprüften Pfad.");

            EnsureProtectedProgramFilesExecutable(finalPath);
            var guardedStream = new ProtectedExecutableFileStream(handle, directoryHandles);
            handle = null;
            directoryHandles.Clear();
            return guardedStream;
        }
        catch
        {
            handle?.Dispose();
            foreach (var directoryHandle in directoryHandles)
                directoryHandle.Dispose();
            throw;
        }
    }

    private static string GetFinalPathFromHandle(Microsoft.Win32.SafeHandles.SafeFileHandle handle)
    {
        var buffer = new System.Text.StringBuilder(32768);
        var length = GetFinalPathNameByHandleW(handle, buffer, (uint)buffer.Capacity, 0);
        if (length == 0 || length >= buffer.Capacity)
            throw new System.ComponentModel.Win32Exception(
                System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                "Der endgültige Programmdateipfad konnte nicht über den Windows-Handle ermittelt werden.");
        return buffer.ToString();
    }

    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    private struct FileAttributeTagInfo
    {
        public uint FileAttributes;
        public uint ReparseTag;
    }

    [System.Runtime.InteropServices.DllImport("kernel32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode, SetLastError = true, ExactSpelling = true)]
    private static extern Microsoft.Win32.SafeHandles.SafeFileHandle CreateFileW(
        string fileName, uint desiredAccess, uint shareMode, IntPtr securityAttributes,
        uint creationDisposition, uint flagsAndAttributes, IntPtr templateFile);

    [System.Runtime.InteropServices.DllImport("kernel32.dll", SetLastError = true)]
    [return: System.Runtime.InteropServices.MarshalAs(System.Runtime.InteropServices.UnmanagedType.Bool)]
    private static extern bool GetFileInformationByHandleEx(
        Microsoft.Win32.SafeHandles.SafeFileHandle file, int fileInformationClass,
        out FileAttributeTagInfo fileInformation, uint bufferSize);

    [System.Runtime.InteropServices.DllImport("kernel32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode, SetLastError = true, ExactSpelling = true)]
    private static extern uint GetFinalPathNameByHandleW(
        Microsoft.Win32.SafeHandles.SafeFileHandle file, System.Text.StringBuilder filePath,
        uint filePathLength, uint flags);

    public static void EnsureProtectedProgramFilesExecutable(string executablePath)
    {
        if (!Path.IsPathFullyQualified(executablePath) || !File.Exists(executablePath))
            throw new InvalidOperationException("Programmdateipfad unter Program Files ist ungültig.");

        var fullPath = NormalizeWindowsPath(executablePath);
        var installRoots = GetProgramFilesInstallRoots();
        var installRoot = installRoots.FirstOrDefault(root =>
            IsPathWithinDirectory(fullPath, root));
        if (installRoot is null)
        {
            var roots = installRoots.Length == 0 ? "<keine>" : string.Join("; ", installRoots);
            throw new InvalidOperationException(
                "Erhöhte Programmstarts benötigen eine Per-Machine-Installation unter Program Files. " +
                $"Diagnose: übergebener Programmdateipfad='{fullPath}'; erkannte Program-Files-Wurzeln='{roots}'.");
        }

        var trustedWriters = new HashSet<SecurityIdentifier>
        {
            new(WellKnownSidType.BuiltinAdministratorsSid, null),
            new(WellKnownSidType.LocalSystemSid, null),
            new SecurityIdentifier("S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464")
        };

        static void RejectUntrustedWriteRules(
            AuthorizationRuleCollection rules,
            HashSet<SecurityIdentifier> trustedWriters,
            string description)
        {
            foreach (FileSystemAccessRule rule in rules)
            {
                if (rule.AccessControlType == AccessControlType.Allow &&
                    rule.IdentityReference is SecurityIdentifier sid &&
                    !trustedWriters.Contains(sid) &&
                    HasWritePermissions(rule.FileSystemRights))
                    throw new InvalidOperationException(
                        $"Controller-Hub-{description} ist für normale Benutzer beschreibbar.");
            }
        }

        if ((File.GetAttributes(fullPath) & FileAttributes.ReparsePoint) != 0)
            throw new InvalidOperationException("Programmdatei darf kein Symlink sein.");
        var fileSecurity = new FileInfo(fullPath)
            .GetAccessControl(AccessControlSections.Access | AccessControlSections.Owner);
        var fileOwner = fileSecurity.GetOwner(typeof(SecurityIdentifier)) as SecurityIdentifier;
        if (fileOwner is null || !IsTrustedInstallOwner(fileOwner))
            throw new InvalidOperationException("Controller-Hub-Programmdatei besitzt keinen vertrauenswürdigen Windows-Eigentümer.");
        RejectUntrustedWriteRules(
            fileSecurity.GetAccessRules(true, true, typeof(SecurityIdentifier)),
            trustedWriters, "Programmdatei");

        var currentDirectory = new DirectoryInfo(Path.GetDirectoryName(fullPath)!);
        while (currentDirectory is not null)
        {
            if ((currentDirectory.Attributes & FileAttributes.ReparsePoint) != 0)
                throw new InvalidOperationException(
                    "Installationsverzeichnisse dürfen keine Junctions oder Symlinks enthalten.");
            var directorySecurity = currentDirectory
                .GetAccessControl(AccessControlSections.Access | AccessControlSections.Owner);
            var directoryOwner = directorySecurity.GetOwner(typeof(SecurityIdentifier)) as SecurityIdentifier;
            if (directoryOwner is null || !IsTrustedInstallOwner(directoryOwner))
                throw new InvalidOperationException("Controller-Hub-Installationsverzeichnis besitzt keinen vertrauenswürdigen Windows-Eigentümer.");
            RejectUntrustedWriteRules(
                directorySecurity.GetAccessRules(true, true, typeof(SecurityIdentifier)),
                trustedWriters, "Installationsverzeichnis");

            if (string.Equals(
                Path.GetFullPath(currentDirectory.FullName).TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar),
                installRoot.TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar),
                StringComparison.OrdinalIgnoreCase))
                break;
            currentDirectory = currentDirectory.Parent;
        }

        if (currentDirectory is null)
            throw new InvalidOperationException("Program Files-Installationswurzel konnte nicht sicher validiert werden.");
    }

    public static void EnsureHelperRuntimeIsProtected()
    {
        var expected = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData),
            "ControllerHub", "HelperRuntime", "controller-hub-xinput-helper.exe");
        var actual = Process.GetCurrentProcess().MainModule?.FileName
            ?? throw new InvalidOperationException("Der aktuelle Helper-Programmdateipfad konnte nicht gelesen werden.");
        if (!string.Equals(Path.GetFullPath(actual), Path.GetFullPath(expected), StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Der erhöhte Helper wird nicht aus dem geschützten ProgramData-Laufzeitverzeichnis ausgeführt.");

        var directory = Path.GetDirectoryName(expected)
            ?? throw new InvalidOperationException("Helper-Laufzeitverzeichnis besitzt keinen Ordner.");
        var controllerRoot = Path.GetDirectoryName(directory)
            ?? throw new InvalidOperationException("Controller-Hub-ProgramData-Verzeichnis besitzt keinen Ordner.");
        EnsureRecoveryDirectoryIsProtected(controllerRoot);
        EnsureRecoveryDirectoryIsProtected(directory);
        EnsureRecoveryFileIsProtected(expected);
    }

    private static void ProtectRecoveryFile(string path)
    {
        var administrators = new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null);
        var system = new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null);
        var users = new SecurityIdentifier(WellKnownSidType.BuiltinUsersSid, null);
        var security = new FileSecurity();
        security.SetAccessRuleProtection(isProtected: true, preserveInheritance: false);
        security.SetOwner(administrators);
        security.AddAccessRule(new FileSystemAccessRule(administrators, FileSystemRights.FullControl, AccessControlType.Allow));
        security.AddAccessRule(new FileSystemAccessRule(system, FileSystemRights.FullControl, AccessControlType.Allow));
        security.AddAccessRule(new FileSystemAccessRule(users, FileSystemRights.Read, AccessControlType.Allow));
        new FileInfo(path).SetAccessControl(security);
    }

    private static void EnsureRecoveryFileIsProtected(string path)
    {
        if (!File.Exists(path)) return;
        if ((File.GetAttributes(path) & FileAttributes.ReparsePoint) != 0)
            throw new InvalidOperationException("HidHide-Recovery-Datei darf kein Symlink sein.");

        var security = new FileInfo(path)
            .GetAccessControl(AccessControlSections.Access | AccessControlSections.Owner);
        var owner = security.GetOwner(typeof(SecurityIdentifier)) as SecurityIdentifier;
        var administrators = new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null);
        if (owner is null || !owner.Equals(administrators))
            throw new InvalidOperationException("HidHide-Recovery-Datei gehört nicht der lokalen Administratorgruppe.");

        var trustedWriters = new HashSet<SecurityIdentifier>
        {
            new(WellKnownSidType.BuiltinAdministratorsSid, null),
            new(WellKnownSidType.LocalSystemSid, null),
            new SecurityIdentifier("S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464")
        };
        foreach (FileSystemAccessRule rule in security.GetAccessRules(true, true, typeof(SecurityIdentifier)))
        {
            if (rule.AccessControlType == AccessControlType.Allow &&
                rule.IdentityReference is SecurityIdentifier sid &&
                !trustedWriters.Contains(sid) &&
                HasWritePermissions(rule.FileSystemRights))
                throw new InvalidOperationException(
                    "HidHide-Recovery-Datei erlaubt einem normalen Benutzer Schreibzugriff.");
        }
    }

    private static void WriteRecoveryStatusAtomically(string path, string value)
    {
        EnsureRecoveryFileIsProtected(path);
        var temporaryPath = path + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try
        {
            var bytes = new System.Text.UTF8Encoding(encoderShouldEmitUTF8Identifier: false).GetBytes(value);
            using (var staged = new FileStream(temporaryPath, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                staged.Write(bytes, 0, bytes.Length);
                staged.Flush(true);
            }
            ProtectRecoveryFile(temporaryPath);
            File.Move(temporaryPath, path, overwrite: true);
        }
        finally
        {
            if (File.Exists(temporaryPath))
                File.Delete(temporaryPath);
        }
    }

    public static string Enable(string appPath, string statePath)
    {
        EnsureControllerHubAppPathIsProtected(appPath);
        EnsureExpectedRecoveryStatePath(statePath);
        var recoveryDirectory = Path.GetDirectoryName(Path.GetFullPath(statePath))!;
        EnsureRecoveryDirectoryIsProtected(recoveryDirectory);
        EnsureRecoveryFileIsProtected(statePath);

        // Recover a mask left behind by a previous abnormal process exit before
        // applying a new session. Cleanup only removes entries owned by us.
        Disable(statePath);
        var recoveryStatusPath = Path.Combine(Path.GetDirectoryName(Path.GetFullPath(statePath))!, "hidhide-recovery-status.txt");
        if (File.Exists(recoveryStatusPath)) File.Delete(recoveryStatusPath);

        EnsureHelperRuntimeIsProtected();
        var helperPath = Process.GetCurrentProcess().MainModule?.FileName
            ?? throw new InvalidOperationException("Der erhöhte XInput-Helper-Pfad konnte für die HidHide-Ausnahmeliste nicht gelesen werden.");

        var cli = FindCli();
        var cloakEnabled = ReadState(cli, "--cloak-state") == "--cloak-on";
        var inverseEnabled = ReadState(cli, "--inv-state") == "--inv-on";
        if (inverseEnabled)
            throw new InvalidOperationException(
                "HidHide verwendet aktuell den umgekehrten Anwendungsfilter. Controller Hub ändert diese globale Benutzereinstellung nicht. Bitte deaktiviere 'Inverse application cloak' in HidHide.");

        var existingDevices = ParseCommandList(Run(cli, "--dev-list"), "--dev-hide");
        if (!cloakEnabled && existingDevices.Count > 0)
            throw new InvalidOperationException(
                "HidHide ist installiert, aber Device Hiding ist ausgeschaltet und enthält bereits andere Geräte. Controller Hub aktiviert den globalen Filter nicht automatisch, um deine bestehenden Controller-Einstellungen nicht zu verändern.");

        var existingApps = ParseCommandList(Run(cli, "--app-list"), "--app-reg");
        var missingAppExceptions = FindMissingAppExceptions(existingApps, appPath, helperPath);
        var appAlreadyAllowed = !missingAppExceptions.Contains(appPath, StringComparer.OrdinalIgnoreCase);
        var helperAlreadyAllowed = !missingAppExceptions.Contains(helperPath, StringComparer.OrdinalIgnoreCase);
        var inventoryText = Run(cli, "--dev-gaming");
        using var inventory = JsonDocument.Parse(inventoryText);
        var paths = FindDualSensePaths(inventory.RootElement);
        if (paths.Count == 0)
            throw new InvalidOperationException(
                "HidHide erkennt keinen angeschlossenen DualSense über USB. Verbinde den Controller neu und versuche es erneut.");
        ValidateRecoveryDevicePaths(paths);

        var addedPaths = paths.Where(path => !existingDevices.Contains(path, StringComparer.OrdinalIgnoreCase))
            .Distinct(StringComparer.OrdinalIgnoreCase).ToArray();
        var state = new MaskState(addedPaths, appPath, !appAlreadyAllowed, !cloakEnabled)
        {
            RestartDevicePaths = paths.ToArray(),
            HelperPath = helperPath,
            AddedHelperApp = !helperAlreadyAllowed
        };
        Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(statePath))!);
        // Persist ownership atomically before touching the global HidHide
        // configuration. A crash must never leave hidden devices without a
        // complete recovery record.
        var temporaryStatePath = statePath + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try
        {
            var bytes = JsonSerializer.SerializeToUtf8Bytes(state);
            using (var staged = new FileStream(temporaryStatePath, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                staged.Write(bytes, 0, bytes.Length);
                staged.Flush(true);
            }
            ProtectRecoveryFile(temporaryStatePath);
            File.Move(temporaryStatePath, statePath, overwrite: true);
        }
        finally
        {
            if (File.Exists(temporaryStatePath))
                File.Delete(temporaryStatePath);
        }

        try
        {
            var args = new List<string>();
            foreach (var exceptionPath in missingAppExceptions)
            {
                args.Add("--app-reg");
                args.Add(exceptionPath);
            }
            foreach (var devicePath in addedPaths)
            {
                args.Add("--dev-hide");
                args.Add(devicePath);
            }
            if (!cloakEnabled) args.Add("--cloak-on");
            if (args.Count > 0) Run(cli, args.ToArray());

            // A successful CLI exit is not proof that the global filter and
            // every exception/device rule reached the driver. Read the live
            // configuration back before restarting any device stack.
            var appliedApps = ParseCommandList(Run(cli, "--app-list"), "--app-reg");
            var appliedDevices = ParseCommandList(Run(cli, "--dev-list"), "--dev-hide");
            var appliedCloakEnabled = ReadState(cli, "--cloak-state") == "--cloak-on";
            EnsureAppliedConfiguration(
                new[] { appPath, helperPath },
                appliedApps,
                paths,
                appliedDevices,
                appliedCloakEnabled);

            // HidHide requires the HID child and its exact USB base-container
            // instance to be hidden for XInput clients. Restart only paths
            // returned for the matched DualSense, never an unrelated USB parent.
            // Activation must fail closed if Windows cannot confirm every
            // inventory path. Otherwise HidHide could be enabled while a device
            // node remains outside the restarted stack and games still see it.
            RestartDeviceStacks(paths, requireAllPresent: true);
            return $"HidHide aktiv. {paths.Count} DualSense-Gerätepfad(e) erkannt; Controller Hub bleibt auf der Ausnahmeliste.";
        }
        catch
        {
            try { Disable(statePath); } catch { }
            throw;
        }
    }

    private static void ValidateRecoveryDevicePaths(IReadOnlyCollection<string> paths)
    {
        if (paths.Count > MaxRecoveryDevicePaths ||
            paths.Any(path => path.Length > 512 || !IsSupportedDualSenseInstancePath(path)))
            throw new InvalidOperationException(
                "Die erkannte DualSense-Geräteliste überschreitet die sicheren HidHide-Recovery-Grenzen.");
    }

    public static bool SelfTestRejectsOversizedRecoveryPathSet()
    {
        var paths = Enumerable.Range(0, MaxRecoveryDevicePaths + 1)
            .Select(index => $@"USB\VID_054C&PID_0CE6\DEVICE-{index}")
            .ToArray();
        try
        {
            ValidateRecoveryDevicePaths(paths);
            return false;
        }
        catch (InvalidOperationException)
        {
            return true;
        }
    }

    private static MaskState ParseRecoveryState(string raw)
    {
        if (System.Text.Encoding.UTF8.GetByteCount(raw) > MaxRecoveryStateBytes)
            throw new InvalidOperationException("Die gespeicherte HidHide-Sitzung überschreitet das Größenlimit.");
        var state = JsonSerializer.Deserialize<MaskState>(raw)
            ?? throw new InvalidOperationException("Die gespeicherte HidHide-Sitzung ist leer.");
        if (state.AddedDevicePaths is null ||
            state.AddedDevicePaths.Length > MaxRecoveryDevicePaths ||
            state.AddedDevicePaths.Any(path =>
                path.Length > 512 || !IsSupportedDualSenseInstancePath(path)) ||
            state.RestartDevicePaths is null ||
            state.RestartDevicePaths.Length > MaxRecoveryDevicePaths ||
            state.RestartDevicePaths.Any(path =>
                path.Length > 512 || !IsSupportedDualSenseInstancePath(path)) ||
            string.IsNullOrWhiteSpace(state.AppPath) ||
            state.AppPath.Length > 1024 ||
            !Path.IsPathFullyQualified(state.AppPath) ||
            (state.HelperPath is not null &&
                (state.HelperPath.Length > 1024 || !Path.IsPathFullyQualified(state.HelperPath))))
            throw new InvalidOperationException(
                "Die gespeicherte HidHide-Sitzung enthält ungültige oder nicht zum DualSense gehörende Wiederherstellungspfade.");
        return state;
    }

    private static MaskState ReadRecoveryState(string path)
    {
        var file = new FileInfo(path);
        if (file.Length > MaxRecoveryStateBytes)
            throw new InvalidOperationException("Die gespeicherte HidHide-Sitzung überschreitet das Größenlimit.");
        return ParseRecoveryState(File.ReadAllText(path));
    }

    public static bool SelfTestCorruptRecoveryState()
    {
        try
        {
            ParseRecoveryState("{ this is not valid recovery json");
            return false;
        }
        catch (JsonException)
        {
            return true;
        }
        catch (InvalidOperationException)
        {
            return true;
        }
    }

    public static bool SelfTestLegacyRecoveryStateDefaultsRestartPaths()
    {
        const string legacy = """{"AddedDevicePaths":[],"AppPath":"C:\\Program Files\\Controller Hub\\Controller Hub.exe","AddedApp":true,"EnabledCloak":false}""";
        var state = ParseRecoveryState(legacy);
        return state.RestartDevicePaths.Length == 0;
    }

    public static string Disable(string statePath)
    {
        EnsureExpectedRecoveryStatePath(statePath);
        var recoveryDirectory = Path.GetDirectoryName(Path.GetFullPath(statePath))
            ?? throw new InvalidOperationException("HidHide-Recovery-Pfad besitzt keinen Ordner.");
        EnsureRecoveryDirectoryIsProtected(recoveryDirectory);
        EnsureRecoveryFileIsProtected(statePath);
        if (!File.Exists(statePath)) return "NO_PENDING_RECOVERY";
        MaskState state;
        try
        {
            state = ReadRecoveryState(statePath);
        }
        catch (Exception ex) when (ex is JsonException or IOException or InvalidOperationException)
        {
            throw new InvalidOperationException(
                "Die gespeicherte HidHide-Sitzung ist beschädigt. HidHide wurde aus Sicherheitsgründen nicht verändert; manuelle Prüfung erforderlich.", ex);
        }

        var cli = FindCli();
        var currentDevices = ParseCommandList(Run(cli, "--dev-list"), "--dev-hide");
        var currentApps = ParseCommandList(Run(cli, "--app-list"), "--app-reg");
        var args = new List<string>();

        foreach (var devicePath in state.AddedDevicePaths)
        {
            if (currentDevices.Contains(devicePath, StringComparer.OrdinalIgnoreCase))
            {
                args.Add("--dev-unhide");
                args.Add(devicePath);
            }
        }
        if (state.AddedApp && currentApps.Contains(state.AppPath, StringComparer.OrdinalIgnoreCase))
        {
            args.Add("--app-unreg");
            args.Add(state.AppPath);
        }
        if (state.AddedHelperApp && !string.IsNullOrWhiteSpace(state.HelperPath) &&
            currentApps.Contains(state.HelperPath, StringComparer.OrdinalIgnoreCase))
        {
            args.Add("--app-unreg");
            args.Add(state.HelperPath);
        }

        // Do not turn off a global cloak unless at least one entry recorded
        // by this session is still present. A fabricated/empty recovery journal
        // must never be able to disable a pre-existing global HidHide setting.
        var shouldDisableCloak = ShouldDisableGlobalCloak(
            state.EnabledCloak, state.AddedDevicePaths, currentDevices);
        if (shouldDisableCloak && ReadState(cli, "--cloak-state") == "--cloak-on")
            args.Add("--cloak-off");

        if (args.Count > 0) Run(cli, args.ToArray());

        var restartPaths = GetRecoveryRestartPaths(state);
        if (state.RestartDevicePaths.Length == 0 && state.AddedApp)
        {
            // Backward compatibility for recovery journals written before
            // RestartDevicePaths existed. Re-enumerate the currently attached
            // DualSense nodes so a pre-existing user mask is re-applied too.
            using var inventory = JsonDocument.Parse(Run(cli, "--dev-gaming"));
            restartPaths = restartPaths
                .Concat(FindDualSensePaths(inventory.RootElement))
                .Distinct(StringComparer.OrdinalIgnoreCase)
                .ToArray();
        }
        RestartDeviceStacks(restartPaths);

        var remainingDevicesAfter = ParseCommandList(Run(cli, "--dev-list"), "--dev-hide");
        if (state.AddedDevicePaths.Any(path => remainingDevicesAfter.Contains(path, StringComparer.OrdinalIgnoreCase)))
            throw new InvalidOperationException("HidHide meldet nach der Wiederherstellung weiterhin mindestens einen von Controller Hub hinzugefügten Gerätepfad als maskiert.");
        var remainingApps = ParseCommandList(Run(cli, "--app-list"), "--app-reg");
        if (state.AddedApp && remainingApps.Contains(state.AppPath, StringComparer.OrdinalIgnoreCase))
            throw new InvalidOperationException("Die Controller-Hub-UI-Ausnahme konnte nicht aus HidHide entfernt werden.");
        if (state.AddedHelperApp && !string.IsNullOrWhiteSpace(state.HelperPath) &&
            remainingApps.Contains(state.HelperPath, StringComparer.OrdinalIgnoreCase))
            throw new InvalidOperationException("Die Controller-Hub-Helper-Ausnahme konnte nicht aus HidHide entfernt werden.");
        if (shouldDisableCloak && remainingDevicesAfter.Count == 0 &&
            ReadState(cli, "--cloak-state") == "--cloak-on")
            throw new InvalidOperationException("Der von Controller Hub aktivierte HidHide-Gerätefilter konnte nicht deaktiviert werden.");

        using var inventoryAfter = JsonDocument.Parse(Run(cli, "--dev-gaming"));
        var dualSensePathsAfter = FindDualSensePaths(inventoryAfter.RootElement);
        var physicalControllerPresent = dualSensePathsAfter.Any(path =>
            path.StartsWith("HID\\", StringComparison.OrdinalIgnoreCase) && IsDevicePresent(path));
        var dualSenseStillMasked = dualSensePathsAfter.Any(path =>
            remainingDevicesAfter.Contains(path, StringComparer.OrdinalIgnoreCase));
        var status = !physicalControllerPresent
            ? "HIDHIDE_RESTORED_UNPLUGGED: Controller-Hub-eigene HidHide-Einträge entfernt. Aktuell wurde kein angeschlossener DualSense-PnP-Knoten nachgewiesen."
            : dualSenseStillMasked
                ? "HIDHIDE_RESTORED_USER_MASKED: Controller-Hub-eigene Einträge entfernt. Mindestens eine bereits vorher vorhandene HidHide-Regel betrifft weiterhin den DualSense."
                : "HIDHIDE_RESTORED_RULES_REMOVED_PNP_PRESENT: Controller-Hub-eigene HidHide-Regeln entfernt und DualSense-PnP-Knoten nach dem Gerätestack-Neustart wieder vorhanden. Ein erfolgreicher Zugriff aus jeder Anwendung ist damit nicht bestätigt.";
        var statusPath = Path.Combine(recoveryDirectory, "hidhide-recovery-status.txt");
        WriteRecoveryStatusAtomically(statusPath, status);
        File.Delete(statePath);
        return status;
    }


    private static string[] GetRecoveryRestartPaths(MaskState state) =>
        state.RestartDevicePaths.Length > 0
            ? state.RestartDevicePaths
            : state.AddedDevicePaths;

    public static bool SelfTestRestoreRestartsPreExistingMaskedDevices()
    {
        var preExistingHid = @"HID\VID_054C&PID_0CE6&MI_03\7&USER-MASKED";
        var preExistingUsb = @"USB\VID_054C&PID_0CE6\7&USER-BASE";
        var state = new MaskState(
            Array.Empty<string>(),
            @"C:\Program Files\Controller Hub\Controller Hub.exe",
            AddedApp: true,
            EnabledCloak: false)
        {
            RestartDevicePaths = new[] { preExistingHid, preExistingUsb }
        };
        var restartPaths = GetRecoveryRestartPaths(state);
        return restartPaths.Contains(preExistingHid, StringComparer.OrdinalIgnoreCase) &&
            restartPaths.Contains(preExistingUsb, StringComparer.OrdinalIgnoreCase) &&
            state.AddedDevicePaths.Length == 0;
    }

    private static bool ShouldDisableGlobalCloak(
        bool enabledBySession,
        IEnumerable<string> sessionAddedPaths,
        IEnumerable<string> currentPaths)
    {
        if (!enabledBySession) return false;
        var current = new HashSet<string>(currentPaths, StringComparer.OrdinalIgnoreCase);
        var owned = new HashSet<string>(sessionAddedPaths, StringComparer.OrdinalIgnoreCase);
        return current.Count > 0 && current.Any(owned.Contains) && current.All(owned.Contains);
    }

    public static bool SelfTestGlobalCloakRestoreRequiresOwnedEntry()
    {
        return !ShouldDisableGlobalCloak(true, Array.Empty<string>(), Array.Empty<string>()) &&
            !ShouldDisableGlobalCloak(true, new[] { @"HID\VID_054C&PID_0CE6&MI_03\7&STALE" }, Array.Empty<string>()) &&
            !ShouldDisableGlobalCloak(true, new[] { @"HID\VID_054C&PID_0CE6&MI_03\7&OWNED" },
                new[] { @"HID\VID_054C&PID_0CE6&MI_03\7&OWNED", @"HID\VID_054C&PID_0CE6&MI_03\7&USER" }) &&
            ShouldDisableGlobalCloak(true, new[] { @"HID\VID_054C&PID_0CE6&MI_03\7&OWNED" },
                new[] { @"HID\VID_054C&PID_0CE6&MI_03\7&OWNED" });
    }

    public static bool SelfTestDisconnectedRecoverySkipsDeviceRestart()
    {
        var restarted = 0;
        RestartPresentDeviceStacks(
            new[] { @"HID\VID_054C&PID_0CE6&MI_03\7&TEST" },
            _ => false,
            _ => restarted++);
        return restarted == 0 &&
            IsSupportedDualSenseInstancePath(@"HID\VID_054C&PID_0CE6&MI_03\7&TEST") &&
            IsSupportedDualSenseInstancePath(@"USB\VID_054C&PID_0DF2\5&TEST") &&
            !IsSupportedDualSenseInstancePath(@"USB\VID_045E&PID_028E\5&XUSB") &&
            !IsSupportedDualSenseInstancePath(@"HID\VID_054C&PID_0CE6") &&
            !IsSupportedDualSenseInstancePath(@"ROOT\VID_054C&PID_0CE6\5&TEST");
    }

    private static void RestartPresentDeviceStacks(
        IEnumerable<string> paths,
        Func<string, bool> isPresent,
        Action<string> restart)
    {
        foreach (var devicePath in paths
                     .Where(IsSupportedDualSenseInstancePath)
                     .Distinct(StringComparer.OrdinalIgnoreCase)
                     .OrderBy(path => path.StartsWith("USB\\", StringComparison.OrdinalIgnoreCase) ? 0 : 1))
        {
            if (isPresent(devicePath)) restart(devicePath);
        }
    }

    private static bool IsSupportedDualSenseInstancePath(string path) =>
        !string.IsNullOrWhiteSpace(path) &&
        Regex.IsMatch(path,
            @"^(HID|USB)\\VID_054C&PID_(0CE6|0DF2)(?:&[^\\]+)*\\[^\\]+$",
            RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);

    private static string[] FindMissingDevicePaths(
        IEnumerable<string> paths,
        Func<string, bool> isPresent) =>
        paths
            .Where(IsSupportedDualSenseInstancePath)
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .Where(path => !isPresent(path))
            .ToArray();

    public static bool SelfTestActivationRequiresEveryDeviceNodePresent()
    {
        var hid = @"HID\VID_054C&PID_0CE6&MI_03\7&TEST";
        var usb = @"USB\VID_054C&PID_0CE6\7&BASE";
        var missing = FindMissingDevicePaths(new[] { hid, usb },
            path => string.Equals(path, hid, StringComparison.OrdinalIgnoreCase));
        return missing.Length == 1 &&
            string.Equals(missing[0], usb, StringComparison.OrdinalIgnoreCase) &&
            FindMissingDevicePaths(new[] { hid, usb }, _ => true).Length == 0;
    }

    private static void RestartDeviceStacks(IEnumerable<string> paths, bool requireAllPresent = false)
    {
        var candidates = paths
            .Where(IsSupportedDualSenseInstancePath)
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .OrderBy(path => path.StartsWith("USB\\", StringComparison.OrdinalIgnoreCase) ? 0 : 1)
            .ToArray();
        var missingBefore = FindMissingDevicePaths(candidates, IsDevicePresent);
        if (requireAllPresent && (candidates.Length == 0 || missingBefore.Length > 0))
            throw new InvalidOperationException(
                "Windows konnte nicht alle erkannten DualSense-Geräteknoten vor dem HidHide-Aktivieren bestätigen. Die Maskierung wird nicht als erfolgreich behandelt: " +
                string.Join("; ", missingBefore));
        var presentBefore = candidates.Except(missingBefore, StringComparer.OrdinalIgnoreCase).ToArray();
        if (presentBefore.Length == 0) return;

        var systemRoot = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
        var pnputil = Path.Combine(systemRoot, "System32", "pnputil.exe");
        if (!File.Exists(pnputil))
            throw new InvalidOperationException("pnputil.exe fehlt; die HidHide-Geräteänderung kann nicht sicher aktiviert werden.");

        RestartPresentDeviceStacks(candidates, IsDevicePresent, devicePath =>
        {
            var start = new ProcessStartInfo(pnputil)
            {
                UseShellExecute = false,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                CreateNoWindow = true
            };
            start.ArgumentList.Add("/restart-device");
            start.ArgumentList.Add(devicePath);
            using var process = Process.Start(start)
                ?? throw new InvalidOperationException("Windows konnte pnputil zum Neustart des DualSense-Gerätestacks nicht starten.");
            var stdoutTask = process.StandardOutput.ReadToEndAsync();
            var stderrTask = process.StandardError.ReadToEndAsync();
            if (!process.WaitForExit(20000))
            {
                try { process.Kill(true); } catch { }
                throw new InvalidOperationException("Der Neustart des DualSense-Gerätestacks hat das Zeitlimit überschritten. Bitte Controller einmal ab- und wieder anstecken.");
            }
            var stdout = stdoutTask.GetAwaiter().GetResult();
            var stderr = stderrTask.GetAwaiter().GetResult();
            if (process.ExitCode != 0)
                throw new InvalidOperationException(
                    "Windows konnte den validierten DualSense-Geräteknoten nicht neu starten. Bitte Controller einmal ab- und wieder anstecken. " +
                    (string.IsNullOrWhiteSpace(stderr) ? stdout.Trim() : stderr.Trim()));
        });

        // PnPUtil's zero exit code only confirms that the command completed.
        // Confirm that every previously present target node has re-enumerated.
        var deadline = DateTime.UtcNow.AddSeconds(10);
        var missing = presentBefore.Where(path => !IsDevicePresent(path)).ToArray();
        while (missing.Length > 0 && DateTime.UtcNow < deadline)
        {
            Thread.Sleep(100);
            missing = presentBefore.Where(path => !IsDevicePresent(path)).ToArray();
        }
        if (missing.Length > 0)
            throw new InvalidOperationException(
                "Windows hat nach dem PnP-Neustart nicht alle zuvor vorhandenen DualSense-Geräteknoten erneut bereitgestellt: " +
                string.Join("; ", missing) + ". Die Wiederherstellung bleibt offen; bitte Controller ab- und wieder anstecken.");
    }

    private static List<string> FindDualSensePaths(JsonElement root)
    {
        var result = new List<string>();
        if (root.ValueKind != JsonValueKind.Array) return result;
        foreach (var container in root.EnumerateArray())
        {
            if (!container.TryGetProperty("devices", out var devices) || devices.ValueKind != JsonValueKind.Array)
                continue;
            foreach (var device in devices.EnumerateArray())
            {
                var path = GetString(device, "deviceInstancePath");
                if (string.IsNullOrWhiteSpace(path)) continue;
                if (!IsSupportedDualSenseInstancePath(path)) continue;
                if (device.TryGetProperty("present", out var present) &&
                    present.ValueKind == JsonValueKind.False) continue;

                // HID instance IDs alone do not identify the transport: a
                // Bluetooth DualSense can also enumerate below HID\\VID_054C.
                // Accept HID children only when HidHideMaestro reports their
                // exact supported USB base-container instance. Direct USB
                // instance paths are independently safe to include.
                var baseContainerPath = GetString(device, "baseContainerDeviceInstancePath");
                var hasUsbBaseContainer =
                    !string.IsNullOrWhiteSpace(baseContainerPath) &&
                    baseContainerPath.StartsWith("USB\\", StringComparison.OrdinalIgnoreCase) &&
                    IsSupportedDualSenseInstancePath(baseContainerPath);
                var isUsbInstancePath = path.StartsWith("USB\\", StringComparison.OrdinalIgnoreCase);
                if (!isUsbInstancePath && !hasUsbBaseContainer) continue;

                result.Add(path);

                // HidHide requires the USB base-container instance as well as
                // the HID child for XInput clients, which can open the parent
                // path and bypass a HID-child-only cloak.
                if (hasUsbBaseContainer)
                    result.Add(baseContainerPath!);
                // Do not cloak an arbitrary XUSB companion path: it can refer
                // to a virtual Xbox node rather than the physical Sony device.
                // Only exact Sony HID/USB instance IDs are eligible here.
            }
        }
        return result.Distinct(StringComparer.OrdinalIgnoreCase).ToList();
    }

    private static string? GetString(JsonElement element, string property) =>
        element.TryGetProperty(property, out var value) && value.ValueKind == JsonValueKind.String
            ? value.GetString()
            : null;

    public static bool SelfTestFindDualSensePathsIncludesUsbAndExcludesBluetooth()
    {
        const string inventory = """
        [
          {
            "devices": [
              {
                "deviceInstancePath": "HID\\VID_054C&PID_0CE6&MI_03\\USB-GAMEPAD",
                "baseContainerDeviceInstancePath": "USB\\VID_054C&PID_0CE6\\USB-BASE",
                "present": true
              },
              {
                "deviceInstancePath": "HID\\VID_054C&PID_0CE6&MI_03\\BT-GAMEPAD",
                "baseContainerDeviceInstancePath": "BTHENUM\\DEV_BTDUALSENSE\\BT-BASE",
                "present": true
              }
            ]
          }
        ]
        """;
        using var document = JsonDocument.Parse(inventory);
        var paths = FindDualSensePaths(document.RootElement);
        return paths.Contains(@"HID\VID_054C&PID_0CE6&MI_03\USB-GAMEPAD", StringComparer.OrdinalIgnoreCase)
            && paths.Contains(@"USB\VID_054C&PID_0CE6\USB-BASE", StringComparer.OrdinalIgnoreCase)
            && !paths.Contains(@"HID\VID_054C&PID_0CE6&MI_03\BT-GAMEPAD", StringComparer.OrdinalIgnoreCase);
    }

    public static bool SelfTestAppListUsesExactPathMatching()
    {
        const string expected = @"C:\Program Files\Controller Hub\Controller Hub.exe";
        var similar = expected + ".backup";
        var output = $"--app-reg \"{similar}\"\r\n--app-reg \"{expected}.old\"";
        var parsed = ParseCommandList(output, "--app-reg");
        if (parsed.Contains(expected)) return false;
        output += $"\r\n--app-reg \"{expected}\"";
        return ParseCommandList(output, "--app-reg").Contains(expected);
    }

    public static bool SelfTestHidHideExceptionsIncludeElevatedHelper()
    {
        const string ui = @"C:\Program Files\Controller Hub\Controller Hub.exe";
        const string helper = @"C:\ProgramData\ControllerHub\HelperRuntime\controller-hub-xinput-helper.exe";
        var existing = new HashSet<string>(new[] { ui.ToUpperInvariant() }, StringComparer.OrdinalIgnoreCase);
        var missing = FindMissingAppExceptions(existing, ui, helper);
        return missing.Length == 1 &&
            string.Equals(missing[0], helper, StringComparison.OrdinalIgnoreCase);
    }

    private static string[] FindMissingAppExceptions(IEnumerable<string> existing, params string[] required)
    {
        var current = new HashSet<string>(existing, StringComparer.OrdinalIgnoreCase);
        return required
            .Where(path => !current.Contains(path))
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .ToArray();
    }

    private static void EnsureAppliedConfiguration(
        IEnumerable<string> requiredApps,
        IEnumerable<string> appliedApps,
        IEnumerable<string> requiredDevices,
        IEnumerable<string> appliedDevices,
        bool cloakEnabled)
    {
        var apps = new HashSet<string>(appliedApps, StringComparer.OrdinalIgnoreCase);
        var devices = new HashSet<string>(appliedDevices, StringComparer.OrdinalIgnoreCase);
        var missingApps = requiredApps.Where(path => !apps.Contains(path)).ToArray();
        var missingDevices = requiredDevices.Where(path => !devices.Contains(path)).ToArray();
        if (missingApps.Length > 0 || missingDevices.Length > 0 || !cloakEnabled)
        {
            var details = new List<string>();
            if (missingApps.Length > 0)
                details.Add("fehlende App-Ausnahmen: " + string.Join("; ", missingApps));
            if (missingDevices.Length > 0)
                details.Add("fehlende Geräte-Maskierungen: " + string.Join("; ", missingDevices));
            if (!cloakEnabled)
                details.Add("globaler HidHide-Filter ist nicht aktiv");
            throw new InvalidOperationException(
                "HidHide-Konfiguration wurde nach dem Anwenden nicht vollständig zurückgelesen: " +
                string.Join(" | ", details));
        }
    }

    public static bool SelfTestAppliedConfigurationRequiresAllThreeParts()
    {
        const string app = @"C:\Program Files\Controller Hub\Controller Hub.exe";
        const string helper = @"C:\ProgramData\ControllerHub\HelperRuntime\controller-hub-xinput-helper.exe";
        const string device = @"HID\VID_054C&PID_0CE6&MI_03\USB-GAMEPAD";
        try
        {
            EnsureAppliedConfiguration(
                new[] { app, helper }, new[] { app, helper },
                new[] { device }, new[] { device }, true);
            EnsureAppliedConfiguration(
                new[] { app, helper }, new[] { app },
                new[] { device }, new[] { device }, true);
            return false;
        }
        catch (InvalidOperationException) { }
        try
        {
            EnsureAppliedConfiguration(
                new[] { app, helper }, new[] { app, helper },
                new[] { device }, Array.Empty<string>(), true);
            return false;
        }
        catch (InvalidOperationException) { }
        try
        {
            EnsureAppliedConfiguration(
                new[] { app, helper }, new[] { app, helper },
                new[] { device }, new[] { device }, false);
            return false;
        }
        catch (InvalidOperationException) { }
        return true;
    }

    private static HashSet<string> ParseCommandList(string output, string command)
    {
        var values = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var line in output.Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries))
        {
            var match = Regex.Match(line.Trim(), "^" + Regex.Escape(command) + @"\s+""?(.*?)""?$");
            if (match.Success && !string.IsNullOrWhiteSpace(match.Groups[1].Value))
                values.Add(match.Groups[1].Value);
        }
        return values;
    }

    private static string ReadState(string cli, string argument) => Run(cli, argument).Trim();

    private static string FindCli()
    {
        var programFiles = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles);
        var candidates = new[]
        {
            Path.Combine(programFiles, "Nefarius Software Solutions", "HidHide", "HidHideCLI.exe"),
            Path.Combine(programFiles, "Nefarius Software Solutions", "HidHide", "x64", "HidHideCLI.exe")
        };
        return candidates.FirstOrDefault(File.Exists)
            ?? throw new InvalidOperationException(
                "HidHide ist nicht installiert. Installiere den offiziellen Nefarius HidHide-Treiber samt CLI und starte Windows danach neu. Universal-XInput wird ohne aktive Geräte-Maskierung nicht gestartet.");
    }

    private static string Run(string cli, params string[] arguments)
    {
        var start = new ProcessStartInfo(cli)
        {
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
            throw new TimeoutException("HidHideCLI hat nach 15 Sekunden nicht geantwortet. Die Wiederherstellungsdaten bleiben erhalten.");
        }
        var stdout = stdoutTask.GetAwaiter().GetResult();
        var stderr = stderrTask.GetAwaiter().GetResult();
        if (process.ExitCode != 0)
            throw new InvalidOperationException(
                "HidHide konnte die Geräte-Maskierung nicht sicher anwenden: " +
                (string.IsNullOrWhiteSpace(stderr) ? stdout.Trim() : stderr.Trim()));
        return stdout;
    }
}
