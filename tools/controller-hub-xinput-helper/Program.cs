using System.Diagnostics;
using System.IO.Pipes;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;
using System.Globalization;
using HIDMaestro;

internal static class Program
{
    private const int ReportLength = 64;
    private const uint LoadLibrarySearchSystem32 = 0x00000800;

    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    private struct NativeXInputGamepad
    {
        public ushort Buttons;
        public byte LeftTrigger;
        public byte RightTrigger;
        public short ThumbLX;
        public short ThumbLY;
        public short ThumbRX;
        public short ThumbRY;
    }

    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    private struct NativeXInputState
    {
        public uint PacketNumber;
        public NativeXInputGamepad Gamepad;
    }

    [System.Runtime.InteropServices.UnmanagedFunctionPointer(System.Runtime.InteropServices.CallingConvention.Winapi)]
    private delegate uint XInputGetStateDelegate(uint userIndex, out NativeXInputState state);

    [System.Runtime.InteropServices.DllImport("kernel32.dll", EntryPoint = "LoadLibraryExW", CharSet = System.Runtime.InteropServices.CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr LoadLibraryExW(string fileName, IntPtr file, uint flags);

    [System.Runtime.InteropServices.DllImport("kernel32.dll", EntryPoint = "GetProcAddress", CharSet = System.Runtime.InteropServices.CharSet.Ansi, SetLastError = true)]
    private static extern IntPtr GetProcAddress(IntPtr module, string procedureName);

    [System.Runtime.InteropServices.DllImport("kernel32.dll", EntryPoint = "FreeLibrary", SetLastError = true)]
    private static extern bool FreeLibrary(IntPtr module);

    private const uint DeviceNodeStarted = 0x00000008;
    private const uint DeviceNodeHasProblem = 0x00000400;

    [System.Runtime.InteropServices.DllImport("cfgmgr32.dll", EntryPoint = "CM_Locate_DevNodeW", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
    private static extern uint CM_Locate_DevNodeW(out uint deviceNode, string deviceInstanceId, uint flags);

    [System.Runtime.InteropServices.DllImport("cfgmgr32.dll", EntryPoint = "CM_Get_DevNode_Status")]
    private static extern uint CM_Get_DevNode_Status(out uint status, out uint problemNumber, uint deviceNode, uint flags);

    // HIDMaestro.Core 2.4.2 creates the xusbCompanion devnode as
    // SWD\\HIDMAESTRO\\HM_<transport-index>. CreateController(profile)
    // uses the transport index as its default identity; TransportIndex is
    // exposed by the pinned SDK. This identifies this helper's own XUSB node,
    // not an arbitrary device that happens to have the same product name.
    private static string BuildHidMaestroXusbDeviceInstanceId(int transportIndex)
    {
        if (transportIndex < 0) throw new ArgumentOutOfRangeException(nameof(transportIndex));
        return $@"SWD\\HIDMAESTRO\\HM_{transportIndex:D4}";
    }

    private static bool TryVerifyHidMaestroXusbDevice(int transportIndex, out string failure)
    {
        var instanceId = BuildHidMaestroXusbDeviceInstanceId(transportIndex);
        var locateResult = CM_Locate_DevNodeW(out var deviceNode, instanceId, 0);
        if (locateResult != 0)
        {
            failure = "own-xusb-device-not-present";
            return false;
        }

        var statusResult = CM_Get_DevNode_Status(out var status, out _, deviceNode, 0);
        if (statusResult != 0)
        {
            failure = "own-xusb-device-status-unavailable";
            return false;
        }

        if ((status & DeviceNodeStarted) == 0 || (status & DeviceNodeHasProblem) != 0)
        {
            failure = "own-xusb-device-not-started";
            return false;
        }

        failure = string.Empty;
        return true;
    }

    private static string BuildPipePath(string pipeName) => @"\\.\pipe\" + pipeName;

    private const uint PipeAccessDuplex = 0x00000003;
    private const uint PipeAccessSystemSecurity = 0x01000000;
    private const uint FileFlagOverlapped = 0x40000000;

    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    private struct NativeSecurityAttributes
    {
        public int Length;
        public IntPtr SecurityDescriptor;
        public int InheritHandle;
    }

    [System.Runtime.InteropServices.DllImport("kernel32.dll", EntryPoint = "CreateNamedPipeW", CharSet = System.Runtime.InteropServices.CharSet.Unicode, SetLastError = true)]
    private static extern Microsoft.Win32.SafeHandles.SafePipeHandle CreateNamedPipeW(
        string pipeName,
        uint openMode,
        uint pipeMode,
        uint maxInstances,
        uint outputBufferSize,
        uint inputBufferSize,
        uint defaultTimeout,
        ref NativeSecurityAttributes securityAttributes);

    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential, CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
    private struct NativeFindData
    {
        public uint FileAttributes;
        public uint CreationTimeLow;
        public uint CreationTimeHigh;
        public uint LastAccessTimeLow;
        public uint LastAccessTimeHigh;
        public uint LastWriteTimeLow;
        public uint LastWriteTimeHigh;
        public uint FileSizeHigh;
        public uint FileSizeLow;
        public uint Reserved0;
        public uint Reserved1;
        [System.Runtime.InteropServices.MarshalAs(System.Runtime.InteropServices.UnmanagedType.ByValTStr, SizeConst = 260)]
        public string FileName;
        [System.Runtime.InteropServices.MarshalAs(System.Runtime.InteropServices.UnmanagedType.ByValTStr, SizeConst = 14)]
        public string AlternateFileName;
    }

    [System.Runtime.InteropServices.DllImport("kernel32.dll", EntryPoint = "FindFirstFileW", CharSet = System.Runtime.InteropServices.CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr FindFirstFile(string pattern, out NativeFindData data);

    [System.Runtime.InteropServices.DllImport("kernel32.dll", EntryPoint = "FindNextFileW", CharSet = System.Runtime.InteropServices.CharSet.Unicode, SetLastError = true)]
    private static extern bool FindNextFile(IntPtr findHandle, out NativeFindData data);

    [System.Runtime.InteropServices.DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool FindClose(IntPtr findHandle);

    private static string ProbeNamedPipeNamespace(string pipeName)
    {
        const long InvalidHandleValue = -1;
        var handle = FindFirstFile(@"\\.\pipe\*", out var data);
        if (handle.ToInt64() == InvalidHandleValue)
            return "enumeration=failed win32=" + System.Runtime.InteropServices.Marshal.GetLastWin32Error();

        var exactVisible = false;
        var matching = new List<string>();
        try
        {
            do
            {
                if (string.Equals(data.FileName, pipeName, StringComparison.OrdinalIgnoreCase))
                    exactVisible = true;
                if (data.FileName.StartsWith("controllerhub-xinput-", StringComparison.OrdinalIgnoreCase) && matching.Count < 8)
                    matching.Add(data.FileName);
            }
            while (FindNextFile(handle, out data));
        }
        finally
        {
            FindClose(handle);
        }

        return "enumeration=ok exactPipeVisible=" + exactVisible +
            " matchingControllerHubPipes=" + (matching.Count == 0 ? "none" : string.Join(",", matching));
    }

    [System.Runtime.InteropServices.DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetNamedPipeInfo(
        Microsoft.Win32.SafeHandles.SafePipeHandle pipe,
        out uint flags,
        out uint outputBufferSize,
        out uint inputBufferSize,
        out uint maxInstances);

    private const uint SeKernelObject = 6;
    private const uint SaclSecurityInformation = 0x00000008;
    private const uint LabelSecurityInformation = 0x00000010;
    private const uint AllSecurityInformation = 0x0000001F;
    private const uint SecurityDescriptorRevision = 1;

    [System.Runtime.InteropServices.DllImport("advapi32.dll", SetLastError = false)]
    private static extern uint GetSecurityInfo(
        Microsoft.Win32.SafeHandles.SafePipeHandle handle,
        uint objectType,
        uint securityInformation,
        IntPtr owner,
        IntPtr group,
        IntPtr dacl,
        IntPtr sacl,
        out IntPtr securityDescriptor);

    [System.Runtime.InteropServices.DllImport("advapi32.dll", EntryPoint = "ConvertSecurityDescriptorToStringSecurityDescriptorW", CharSet = System.Runtime.InteropServices.CharSet.Unicode, SetLastError = true)]
    private static extern bool ConvertSecurityDescriptorToStringSecurityDescriptor(
        IntPtr securityDescriptor,
        uint stringSDRevision,
        uint securityInformation,
        out IntPtr stringSecurityDescriptor,
        out uint stringSecurityDescriptorLength);

    private static string ReadNativePipeSecurityDescriptor(
        Microsoft.Win32.SafeHandles.SafePipeHandle pipe)
    {
        var status = GetSecurityInfo(
            pipe,
            SeKernelObject,
            SaclSecurityInformation | LabelSecurityInformation,
            IntPtr.Zero,
            IntPtr.Zero,
            IntPtr.Zero,
            IntPtr.Zero,
            out var descriptor);
        if (status != 0)
            throw new System.ComponentModel.Win32Exception(
                unchecked((int)status),
                "GetSecurityInfo konnte die SACL/Integrity-Label der Named-Pipe nicht lesen.");

        try
        {
            if (!ConvertSecurityDescriptorToStringSecurityDescriptor(
                    descriptor,
                    SecurityDescriptorRevision,
                    AllSecurityInformation,
                    out var stringDescriptor,
                    out _))
                throw new System.ComponentModel.Win32Exception(
                    System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                    "Der native Named-Pipe-Sicherheitsdeskriptor konnte nicht in SDDL umgewandelt werden.");

            try
            {
                return System.Runtime.InteropServices.Marshal.PtrToStringUni(stringDescriptor)
                    ?? throw new InvalidOperationException("Native SDDL conversion returned null.");
            }
            finally
            {
                LocalFree(stringDescriptor);
            }
        }
        finally
        {
            LocalFree(descriptor);
        }
    }

    private static NamedPipeServerStream CreatePipeServer(string pipeName, PipeSecurity pipeSecurity)
    {
        // The helper runs elevated (High IL), while Controller Hub runs at Medium IL.
        // An elevated-created pipe without an explicit mandatory label can inherit
        // a High integrity label and reject the unelevated client despite its DACL.
        // Keep the per-client SID DACL and explicitly label the pipe Medium with
        // NO_WRITE_UP: the Medium client can connect, lower-integrity callers cannot
        // write, and the elevated helper retains full access.
        var daclSddl = pipeSecurity.GetSecurityDescriptorSddlForm(AccessControlSections.Access);
        var securityDescriptorSddl = daclSddl + "S:(ML;;NW;;;ME)";
        Console.Error.WriteLine(
            $"PIPE_SECURITY_REQUEST name={pipeName} sddl={securityDescriptorSddl} openMode=0x{(PipeAccessDuplex | PipeAccessSystemSecurity | FileFlagOverlapped):X8} pipeMode=0x00000000 maxInstances=1 outputBufferSize=4096 inputBufferSize=4096 defaultTimeout=0");
        var rawSecurityDescriptor = new RawSecurityDescriptor(securityDescriptorSddl);
        var securityDescriptor = new byte[rawSecurityDescriptor.BinaryLength];
        rawSecurityDescriptor.GetBinaryForm(securityDescriptor, 0);
        var descriptorPointer = System.Runtime.InteropServices.Marshal.AllocHGlobal(securityDescriptor.Length);
        try
        {
            System.Runtime.InteropServices.Marshal.Copy(
                securityDescriptor, 0, descriptorPointer, securityDescriptor.Length);
            var securityAttributes = new NativeSecurityAttributes
            {
                Length = System.Runtime.InteropServices.Marshal.SizeOf<NativeSecurityAttributes>(),
                SecurityDescriptor = descriptorPointer,
                InheritHandle = 0
            };

            var pipeHandle = WithSecurityPrivilege(() =>
            {
                var handle = CreateNamedPipeW(
                    BuildPipePath(pipeName),
                    PipeAccessDuplex | PipeAccessSystemSecurity | FileFlagOverlapped,
                    0,
                    1,
                    4096,
                    4096,
                    0,
                    ref securityAttributes);
                if (handle.IsInvalid)
                {
                    var error = System.Runtime.InteropServices.Marshal.GetLastWin32Error();
                    Console.Error.WriteLine(
                        $"PIPE_CREATE_FAILED name={pipeName} fullPath={BuildPipePath(pipeName)} win32={error}");
                    handle.Dispose();
                    throw new System.ComponentModel.Win32Exception(
                        error, "CreateNamedPipeW konnte den XInput-Kanal nicht erzeugen.");
                }
                Console.Error.WriteLine(
                    $"PIPE_CREATE_SUCCEEDED name={pipeName} fullPath={BuildPipePath(pipeName)} handle=0x{handle.DangerousGetHandle().ToInt64():X} isInvalid={handle.IsInvalid} isClosed={handle.IsClosed}");
                return handle;
            });

            try
            {
                var server = new NamedPipeServerStream(
                    PipeDirection.InOut, true, false, pipeHandle);
                try
                {
                    var infoOk = GetNamedPipeInfo(
                        server.SafePipeHandle,
                        out var pipeFlags,
                        out var outputBufferSize,
                        out var inputBufferSize,
                        out var maxInstances);
                    var infoError = infoOk ? 0 : System.Runtime.InteropServices.Marshal.GetLastWin32Error();
                    Console.Error.WriteLine(
                        $"PIPE_NATIVE_INFO name={pipeName} querySucceeded={infoOk} win32={infoError} flags=0x{pipeFlags:X8} outputBufferSize={outputBufferSize} inputBufferSize={inputBufferSize} maxInstances={maxInstances} managedIsAsync={server.IsAsync} managedCanRead={server.CanRead} managedCanWrite={server.CanWrite}");

                    try
                    {
                        var managedSddl = WithSecurityPrivilege(() =>
                            server.GetAccessControl().GetSecurityDescriptorSddlForm(AccessControlSections.All));
                        Console.Error.WriteLine(
                            $"PIPE_SECURITY_MANAGED_READBACK name={pipeName} sddl={managedSddl}");
                    }
                    catch (Exception securityReadException)
                    {
                        Console.Error.WriteLine(
                            $"PIPE_SECURITY_MANAGED_READBACK_FAILED name={pipeName} exception={securityReadException.GetType().Name} message={securityReadException.Message}");
                    }

                    try
                    {
                        var nativeSddl = WithSecurityPrivilege(() =>
                            ReadNativePipeSecurityDescriptor(server.SafePipeHandle));
                        Console.Error.WriteLine(
                            $"PIPE_SECURITY_NATIVE_READBACK name={pipeName} sddl={nativeSddl}");
                    }
                    catch (Exception securityReadException)
                    {
                        var nativeErrorCode = securityReadException is System.ComponentModel.Win32Exception win32Exception
                            ? win32Exception.NativeErrorCode
                            : 0;
                        Console.Error.WriteLine(
                            $"PIPE_SECURITY_NATIVE_READBACK_FAILED name={pipeName} exception={securityReadException.GetType().Name} nativeErrorCode={nativeErrorCode} hresult=0x{securityReadException.HResult:X8} message={securityReadException.Message}");
                    }
                }
                catch
                {
                    server.Dispose();
                    throw;
                }
                return server;
            }
            catch
            {
                pipeHandle.Dispose();
                throw;
            }
        }
        finally
        {
            System.Runtime.InteropServices.Marshal.FreeHGlobal(descriptorPointer);
        }
    }

    [System.Runtime.InteropServices.DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetNamedPipeServerProcessId(
        Microsoft.Win32.SafeHandles.SafePipeHandle pipe,
        out uint serverProcessId);

    [System.Runtime.InteropServices.DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetNamedPipeClientProcessId(
        Microsoft.Win32.SafeHandles.SafePipeHandle pipe,
        out uint clientProcessId);

    [System.Runtime.InteropServices.DllImport("advapi32.dll", SetLastError = true)]
    private static extern bool OpenProcessToken(
        IntPtr processHandle,
        uint desiredAccess,
        out Microsoft.Win32.SafeHandles.SafeAccessTokenHandle tokenHandle);

    private const uint TokenQuery = 0x0008;
    private const int TokenStatisticsClass = 10;

    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    private struct NativeTokenStatistics
    {
        public NativeLuid TokenId;
        public NativeLuid AuthenticationId;
        public long ExpirationTime;
        public int TokenType;
        public int ImpersonationLevel;
        public uint DynamicCharged;
        public uint DynamicAvailable;
        public uint GroupCount;
        public uint PrivilegeCount;
        public NativeLuid ModifiedId;
    }

    [System.Runtime.InteropServices.DllImport("advapi32.dll", SetLastError = true)]
    private static extern bool GetTokenInformation(
        Microsoft.Win32.SafeHandles.SafeAccessTokenHandle tokenHandle,
        int tokenInformationClass,
        IntPtr tokenInformation,
        int tokenInformationLength,
        out int returnLength);

    private const int TokenSessionIdClass = 12;
    private const int TokenElevationTypeClass = 18;
    private const int TokenLogonSidClass = 28;

    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    private struct NativeSidAndAttributes
    {
        public IntPtr Sid;
        public uint Attributes;
    }

    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    private struct NativeTokenGroupsFirstEntry
    {
        public uint GroupCount;
        public NativeSidAndAttributes FirstGroup;
    }

    private static string ReadTokenSidInformation(
        Microsoft.Win32.SafeHandles.SafeAccessTokenHandle tokenHandle,
        int informationClass)
    {
        GetTokenInformation(tokenHandle, informationClass, IntPtr.Zero, 0, out var requiredLength);
        var sizingError = System.Runtime.InteropServices.Marshal.GetLastWin32Error();
        if (requiredLength <= 0)
            throw new System.ComponentModel.Win32Exception(sizingError, "Token-SID-Information konnte nicht abgefragt werden.");

        var buffer = System.Runtime.InteropServices.Marshal.AllocHGlobal(requiredLength);
        try
        {
            if (!GetTokenInformation(tokenHandle, informationClass, buffer, requiredLength, out _))
                throw new System.ComponentModel.Win32Exception(
                    System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                    "Token-SID-Information konnte nicht gelesen werden.");

            var groups = System.Runtime.InteropServices.Marshal.PtrToStructure<NativeTokenGroupsFirstEntry>(buffer);
            if (groups.GroupCount == 0 || groups.FirstGroup.Sid == IntPtr.Zero)
                return "none";
            return new SecurityIdentifier(groups.FirstGroup.Sid).Value;
        }
        finally
        {
            System.Runtime.InteropServices.Marshal.FreeHGlobal(buffer);
        }
    }

    private static string ReadTokenIntegritySid(
        Microsoft.Win32.SafeHandles.SafeAccessTokenHandle tokenHandle)
    {
        GetTokenInformation(tokenHandle, TokenIntegrityLevelClass, IntPtr.Zero, 0, out var requiredLength);
        var sizingError = System.Runtime.InteropServices.Marshal.GetLastWin32Error();
        if (requiredLength < System.Runtime.InteropServices.Marshal.SizeOf<NativeSidAndAttributes>())
            throw new System.ComponentModel.Win32Exception(sizingError, "Token-Integritätsstufe konnte nicht abgefragt werden.");

        var buffer = System.Runtime.InteropServices.Marshal.AllocHGlobal(requiredLength);
        try
        {
            if (!GetTokenInformation(tokenHandle, TokenIntegrityLevelClass, buffer, requiredLength, out _))
                throw new System.ComponentModel.Win32Exception(
                    System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                    "Token-Integritätsstufe konnte nicht gelesen werden.");
            var label = System.Runtime.InteropServices.Marshal.PtrToStructure<NativeSidAndAttributes>(buffer);
            if (label.Sid == IntPtr.Zero)
                return "unknown";
            return new SecurityIdentifier(label.Sid).Value;
        }
        finally
        {
            System.Runtime.InteropServices.Marshal.FreeHGlobal(buffer);
        }
    }

    private static string GetTokenContextSummary(
        Microsoft.Win32.SafeHandles.SafeAccessTokenHandle tokenHandle)
    {
        var authenticationId = GetTokenAuthenticationId(tokenHandle);

        var sessionBuffer = System.Runtime.InteropServices.Marshal.AllocHGlobal(sizeof(uint));
        string sessionId;
        try
        {
            if (!GetTokenInformation(tokenHandle, TokenSessionIdClass, sessionBuffer, sizeof(uint), out _))
                throw new System.ComponentModel.Win32Exception(
                    System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                    "Token-Session-ID konnte nicht gelesen werden.");
            sessionId = unchecked((uint)System.Runtime.InteropServices.Marshal.ReadInt32(sessionBuffer)).ToString(CultureInfo.InvariantCulture);
        }
        finally
        {
            System.Runtime.InteropServices.Marshal.FreeHGlobal(sessionBuffer);
        }

        var elevationBuffer = System.Runtime.InteropServices.Marshal.AllocHGlobal(sizeof(int));
        string elevationType;
        try
        {
            if (!GetTokenInformation(tokenHandle, TokenElevationTypeClass, elevationBuffer, sizeof(int), out _))
                throw new System.ComponentModel.Win32Exception(
                    System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                    "Token-Elevation-Type konnte nicht gelesen werden.");
            elevationType = System.Runtime.InteropServices.Marshal.ReadInt32(elevationBuffer) switch
            {
                1 => "Default",
                2 => "Full",
                3 => "Limited",
                var value => value.ToString(CultureInfo.InvariantCulture)
            };
        }
        finally
        {
            System.Runtime.InteropServices.Marshal.FreeHGlobal(elevationBuffer);
        }

        var logonSid = ReadTokenSidInformation(tokenHandle, TokenLogonSidClass);
        var integritySid = ReadTokenIntegritySid(tokenHandle);
        return $"authenticationId={authenticationId} sessionId={sessionId} elevationType={elevationType} logonSid={logonSid} integritySid={integritySid}";
    }

    private static string GetTokenAuthenticationId(
        Microsoft.Win32.SafeHandles.SafeAccessTokenHandle tokenHandle)
    {
        GetTokenInformation(tokenHandle, TokenStatisticsClass, IntPtr.Zero, 0, out var requiredLength);
        var sizingError = System.Runtime.InteropServices.Marshal.GetLastWin32Error();
        if (requiredLength < System.Runtime.InteropServices.Marshal.SizeOf<NativeTokenStatistics>())
            throw new System.ComponentModel.Win32Exception(
                sizingError, "Die Logon-ID des Prozess-Tokens konnte nicht abgefragt werden.");

        var buffer = System.Runtime.InteropServices.Marshal.AllocHGlobal(requiredLength);
        try
        {
            if (!GetTokenInformation(
                    tokenHandle, TokenStatisticsClass, buffer, requiredLength, out _))
                throw new System.ComponentModel.Win32Exception(
                    System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                    "Die Logon-ID des Prozess-Tokens konnte nicht gelesen werden.");
            var statistics = System.Runtime.InteropServices.Marshal.PtrToStructure<NativeTokenStatistics>(buffer);
            return $"{statistics.AuthenticationId.HighPart:X8}:{statistics.AuthenticationId.LowPart:X8}";
        }
        finally
        {
            System.Runtime.InteropServices.Marshal.FreeHGlobal(buffer);
        }
    }
    private const uint TokenAdjustPrivileges = 0x0020;
    private const uint SePrivilegeEnabled = 0x00000002;
    private const int ErrorNotAllAssigned = 1300;

    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    private struct NativeLuid
    {
        public uint LowPart;
        public int HighPart;
    }

    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    private struct NativeLuidAndAttributes
    {
        public NativeLuid Luid;
        public uint Attributes;
    }

    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    private struct NativeTokenPrivileges
    {
        public uint PrivilegeCount;
        public NativeLuidAndAttributes Privileges;
    }

    [System.Runtime.InteropServices.DllImport("advapi32.dll", EntryPoint = "LookupPrivilegeValueW", CharSet = System.Runtime.InteropServices.CharSet.Unicode, SetLastError = true)]
    private static extern bool LookupPrivilegeValue(
        string? systemName,
        string name,
        out NativeLuid luid);

    [System.Runtime.InteropServices.DllImport("advapi32.dll", SetLastError = true)]
    private static extern bool AdjustTokenPrivileges(
        Microsoft.Win32.SafeHandles.SafeAccessTokenHandle tokenHandle,
        bool disableAllPrivileges,
        IntPtr newState,
        uint bufferLength,
        IntPtr previousState,
        IntPtr returnLength);

    private static T WithSecurityPrivilege<T>(Func<T> action)
    {
        using var currentProcess = Process.GetCurrentProcess();
        if (!OpenProcessToken(
                currentProcess.Handle,
                TokenQuery | TokenAdjustPrivileges,
                out var token))
            throw new System.ComponentModel.Win32Exception(
                System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                "Das Helper-Token konnte für die Named-Pipe-Sicherheitskonfiguration nicht geöffnet werden.");

        using (token)
        {
            if (!LookupPrivilegeValue(null, "SeSecurityPrivilege", out var luid))
                throw new System.ComponentModel.Win32Exception(
                    System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                    "SeSecurityPrivilege konnte nicht aufgelöst werden.");

            var privileges = new NativeTokenPrivileges
            {
                PrivilegeCount = 1,
                Privileges = new NativeLuidAndAttributes
                {
                    Luid = luid,
                    Attributes = SePrivilegeEnabled
                }
            };

            var statePointer = System.Runtime.InteropServices.Marshal.AllocHGlobal(
                System.Runtime.InteropServices.Marshal.SizeOf<NativeTokenPrivileges>());
            var previousStatePointer = System.Runtime.InteropServices.Marshal.AllocHGlobal(256);
            var returnLengthPointer = System.Runtime.InteropServices.Marshal.AllocHGlobal(sizeof(uint));
            try
            {
                System.Runtime.InteropServices.Marshal.StructureToPtr(privileges, statePointer, false);
                System.Runtime.InteropServices.Marshal.WriteInt32(returnLengthPointer, 0);
                if (!AdjustTokenPrivileges(
                        token, false, statePointer, 256, previousStatePointer, returnLengthPointer))
                    throw new System.ComponentModel.Win32Exception(
                        System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                        "SeSecurityPrivilege konnte nicht aktiviert werden.");

                var enableError = System.Runtime.InteropServices.Marshal.GetLastWin32Error();
                if (enableError == ErrorNotAllAssigned)
                    throw new UnauthorizedAccessException(
                        "Das erhöhte Helper-Token besitzt SeSecurityPrivilege nicht; eine medium-integrity Named Pipe kann daher nicht sicher erstellt werden.");
                if (enableError != 0)
                    throw new System.ComponentModel.Win32Exception(
                        enableError, "SeSecurityPrivilege konnte nicht zuverlässig aktiviert werden.");

                try
                {
                    return action();
                }
                finally
                {
                    var previousLength = System.Runtime.InteropServices.Marshal.ReadInt32(returnLengthPointer);
                    if (previousLength > 0 && previousLength <= 256 &&
                        !AdjustTokenPrivileges(token, false, previousStatePointer, 0, IntPtr.Zero, IntPtr.Zero))
                    {
                        Console.Error.WriteLine(
                            "WARNUNG: Der vorherige Zustand von SeSecurityPrivilege konnte nicht wiederhergestellt werden: " +
                            System.Runtime.InteropServices.Marshal.GetLastWin32Error());
                    }
                }
            }
            finally
            {
                System.Runtime.InteropServices.Marshal.FreeHGlobal(returnLengthPointer);
                System.Runtime.InteropServices.Marshal.FreeHGlobal(previousStatePointer);
                System.Runtime.InteropServices.Marshal.FreeHGlobal(statePointer);
            }
        }
    }

    private static bool TryGetExpectedClientPid(string pipeName, out int processId)
    {
        processId = 0;
        var parts = pipeName.Split('-');
        return parts.Length == 4 &&
            parts[0] == "controllerhub" &&
            parts[1] == "xinput" &&
            int.TryParse(parts[2], out processId) &&
            processId > 0 &&
            ulong.TryParse(parts[3], out _);
    }

    private static int Main(string[] args)
    {
        // Start-Process redirects stdout/stderr to files. Force UTF-8 so the
        // elevated broker can decode localized Windows exception messages
        // deterministically instead of interpreting the active OEM code page.
        Console.OutputEncoding = new System.Text.UTF8Encoding(false);
        Console.InputEncoding = new System.Text.UTF8Encoding(false);
        if (args.Length == 2 && args[0] == "--pipe-self-test-client") return RunPipeSelfTestClient(args[1]);
        if (args.Length == 1 && args[0] == "--self-test") return RunSelfTests();
        if (args.Length == 2 && args[0] == "--install-driver" && !string.IsNullOrWhiteSpace(args[1]))
            return InstallDriverOnly(args[1]);
        if (args.Length == 3 && args[0] == "--uninstall-driver" &&
            !string.IsNullOrWhiteSpace(args[1]) && !string.IsNullOrWhiteSpace(args[2]))
            return UninstallDriverOnly(args[1], args[2]);
        if (args.Length == 3 && args[0] == "--install-hidhide" &&
            !string.IsNullOrWhiteSpace(args[1]) && !string.IsNullOrWhiteSpace(args[2]))
            return InstallHidHideOnly(args[1], args[2]);
        if (args.Length == 2 && args[0] == "--verify-hidhide-installer" && !string.IsNullOrWhiteSpace(args[1]))
            return VerifyHidHideInstaller(args[1]);
        if (args.Length == 3 && args[0] == "--restore-hidhide" &&
            !string.IsNullOrWhiteSpace(args[1]) && !string.IsNullOrWhiteSpace(args[2]))
            return RestoreHidHideOnly(args[1], args[2]);
        if (args.Length != 6 || args[0] != "--pipe" ||
            string.IsNullOrWhiteSpace(args[1]) ||
            args[1].Any(c => !char.IsAsciiLetterOrDigit(c) && c != '-') ||
            args[2] != "--app-path" || string.IsNullOrWhiteSpace(args[3]) ||
            args[4] != "--mask-state" || string.IsNullOrWhiteSpace(args[5]))
        {
            Console.Error.WriteLine("Ungültige Startparameter.");
            return 2;
        }

        var appPath = args[3];
        var maskStatePath = args[5];
        if (!TryGetExpectedClientPid(args[1], out var expectedClientPid))
        {
            Console.Error.WriteLine("Ungültiger oder nicht authentifizierbarer Pipe-Name.");
            return 2;
        }

        try
        {
            if (!new WindowsPrincipal(WindowsIdentity.GetCurrent())
                    .IsInRole(WindowsBuiltInRole.Administrator))
                throw new UnauthorizedAccessException("Der XInput-Helfer benötigt Administratorrechte.");
            HidHideMask.EnsureHelperRuntimeIsProtected();

            // UAC can elevate with alternate administrator credentials. The
            // elevated helper identity may therefore differ from the unelevated
            // Controller Hub user. Build the pipe DACL from the exact client PID
            // encoded in the pipe name; the connected PID and executable path are
            // still authenticated below before any controller operation begins.
            using var expectedClient = Process.GetProcessById(expectedClientPid);
            if (!OpenProcessToken(expectedClient.Handle, TokenQuery, out var clientToken))
                throw new System.ComponentModel.Win32Exception(
                    System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                    "Das Benutzer-Token des erwarteten Controller-Hub-Prozesses konnte nicht gelesen werden.");
            using var clientTokenLifetime = clientToken;
            using var clientIdentity = new WindowsIdentity(clientToken.DangerousGetHandle());
            var userSid = clientIdentity.User
                ?? throw new UnauthorizedAccessException("Die Benutzer-SID des Controller-Hub-Prozesses konnte nicht ermittelt werden.");
            var helperIdentity = WindowsIdentity.GetCurrent();
            var helperSid = helperIdentity.User?.Value ?? "unknown";
            var helperSessionId = Process.GetCurrentProcess().SessionId;
            var expectedClientSid = userSid.Value;
            var expectedClientSessionId = expectedClient.SessionId;
            var clientAuthenticationId = GetTokenAuthenticationId(clientToken);
            using var helperProcess = Process.GetCurrentProcess();
            if (!OpenProcessToken(helperProcess.Handle, TokenQuery, out var helperToken))
                throw new System.ComponentModel.Win32Exception(
                    System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                    "Das eigene Helper-Token konnte zur Logon-ID-Prüfung nicht geöffnet werden.");
            using var helperTokenLifetime = helperToken;
            var helperAuthenticationId = GetTokenAuthenticationId(helperToken);
            var clientTokenContext = GetTokenContextSummary(clientToken);
            var helperTokenContext = GetTokenContextSummary(helperToken);
            Console.Error.WriteLine(
                $"PIPE_TOKEN_CONTEXT name={args[1]} client=[{clientTokenContext}] helper=[{helperTokenContext}] sameLogonSession={string.Equals(clientAuthenticationId, helperAuthenticationId, StringComparison.Ordinal)}");
            Console.Error.WriteLine(
                $"PIPE_CONNECT_PREPARE name={args[1]} expectedServerPid={expectedClientPid} helperPid={Environment.ProcessId} sessionId={helperSessionId}");

            // The unelevated Controller Hub process creates the pipe before
            // UAC. The elevated helper connects to that existing endpoint.
            // A random per-launch name plus kernel-reported server PID
            // authentication prevents a same-user process from impersonating it.
            using var pipe = new NamedPipeClientStream(
                ".", args[1], PipeDirection.InOut, PipeOptions.None);
            pipe.Connect(120000);
            if (!GetNamedPipeServerProcessId(pipe.SafePipeHandle, out var serverPid))
                throw new System.ComponentModel.Win32Exception(
                    System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                    "Der Named-Pipe-Server konnte nicht authentifiziert werden.");
            if (serverPid != (uint)expectedClientPid)
                throw new UnauthorizedAccessException(
                    $"Falscher Named-Pipe-Server: erwartet wurde Controller-Hub-PID {expectedClientPid}, Windows meldet {serverPid}.");
            Console.Error.WriteLine($"PIPE_CONNECTED name={args[1]} serverPid={serverPid} helperPid={Environment.ProcessId}");
            WritePipeLine(pipe, "HELLO:" + Environment.ProcessId);
            var mapping = ParseMappingConfiguration(ReadPipeLine(pipe, 256));
            var outputForwardingEnabled = 0;
            var pendingRumbleLock = new object();
            byte pendingLeftMotor = 0;
            byte pendingRightMotor = 0;
            var hasPendingRumble = false;

            Action? neutralizeOutput = null;
            try
            {
                var maskStatus = HidHideMask.Enable(appPath, maskStatePath);
                using var context = new HMContext();
                context.LoadDefaultProfiles();
                // Driver deployment is a separate, explicitly consented action.
                // Starting controller compatibility must never reinstall or upgrade a
                // machine-wide driver behind the user's back.
                if (!context.IsDriverInstalled)
                    throw new InvalidOperationException(
                        "Der HIDMaestro-Treiber ist nicht installiert oder sein Status konnte nicht sicher gelesen werden. " +
                        "Installiere bzw. aktualisiere ihn zuerst über Controller Hub > Updates.");

                var profile = context.GetProfile("xbox-360-wired")
                    ?? throw new InvalidOperationException("Das HIDMaestro-Xbox-360-Profil fehlt.");
                using var controller = context.CreateController(profile);
                neutralizeOutput = () => controller.SubmitState(NeutralState(profile));
                controller.OutputReceived += (_, packet) =>
                {
                    if (packet.Source != HMOutputSource.XInput ||
                        !TryParseXInputRumble(packet.Data.Span, out var leftMotor, out var rightMotor))
                        return;
                    lock (pendingRumbleLock)
                    {
                        if (System.Threading.Volatile.Read(ref outputForwardingEnabled) == 0)
                        {
                            pendingLeftMotor = leftMotor;
                            pendingRightMotor = rightMotor;
                            hasPendingRumble = true;
                            return;
                        }
                        try { WritePipeLine(pipe, $"RUMBLE:{leftMotor}:{rightMotor}"); }
                        catch (Exception error) when (error is IOException or ObjectDisposedException)
                        {
                            // The bridge is already shutting down; a late driver
                            // callback must not crash the elevated helper process.
                        }
                    }
                };
                controller.SubmitState(NeutralState(profile));
                var driverVersion = controller.DriverVersion?.ToString();
                if (string.IsNullOrWhiteSpace(driverVersion))
                    throw new InvalidOperationException("Die gestartete HIDMaestro-Instanz hat keine aktive Treiberversion gemeldet.");
                WritePipeLine(pipe, "READY:Treiber vorhanden · Version " + driverVersion + " · " + maskStatus);
                lock (pendingRumbleLock)
                {
                    System.Threading.Volatile.Write(ref outputForwardingEnabled, 1);
                    if (hasPendingRumble)
                    {
                        WritePipeLine(pipe, $"RUMBLE:{pendingLeftMotor}:{pendingRightMotor}");
                        hasPendingRumble = false;
                    }
                }

                var report = new byte[ReportLength];
                while (true)
                {
                    try { pipe.ReadExactly(report); }
                    catch (EndOfStreamException) { break; }

                    // 0x7F frames are control messages, not HID reports. Their
                    // fixed 64-byte size preserves framing on the bidirectional pipe.
                    if (report[0] == 0x7f)
                    {
                        var configuration = Encoding.UTF8.GetString(report, 1, report.Length - 1).TrimEnd('\0');
                        mapping = ParseMappingConfiguration(configuration, out var generation);
                        if (generation.HasValue)
                            WritePipeLine(pipe, $"CONFIG_APPLIED:{generation.Value}");
                        continue;
                    }
                    if (report[0] == 0x7e)
                    {
                        var request = Encoding.UTF8.GetString(report, 1, report.Length - 1).TrimEnd('\0');
                        if (TryParseOutputProofRequest(request, out var proofGeneration))
                        {
                            var proof = RunVirtualOutputProof(state => controller.SubmitState(state), profile, controller.TransportIndex);
                            WritePipeLine(pipe, $"OUTPUT_PROOF:{proofGeneration}:{proof}");
                        }
                        else
                        {
                            WritePipeLine(pipe, "ERROR:InvalidOutputProofRequest");
                        }
                        continue;
                    }

                    // Measure only work after the complete report reaches the
                    // elevated helper. Aggregation is in-memory; disk I/O occurs
                    // once per reporting window, never on every controller input.
                    var state = MapDualSenseReport(report, profile, mapping);
                    if (state.HasValue)
                        controller.SubmitState(state.Value);
                }
            }
            catch (Exception ex)
            {
                try { WritePipeLine(pipe, "ERROR:" + ex.GetType().Name + ": " + ex.Message); }
                catch { }
                return 1;
            }
            finally
            {
                lock (pendingRumbleLock)
                {
                    System.Threading.Volatile.Write(ref outputForwardingEnabled, 0);
                    hasPendingRumble = false;
                }

                // A disconnected or failed pipe can leave HIDMaestro holding the
                // last submitted gamepad state. Neutralize the virtual controller
                // locally before restoring HidHide; this must not depend on a
                // final write from the Rust client, which may no longer be reachable.
                if (neutralizeOutput is not null && !TryNeutralizeOutput(neutralizeOutput))
                    Console.Error.WriteLine("XInput output could not be neutralized during helper shutdown.");

                // Restore only the HidHide entries created by this session.
                // Existing user entries and a pre-existing global cloak remain untouched.
                try
                {
                    HidHideMask.Disable(maskStatePath);
                }
                catch (Exception cleanupError)
                {
                    try { WritePipeLine(pipe, "ERROR:HidHideCleanup:" + cleanupError.Message); }
                    catch { }
                    throw;
                }
            }
            return 0;
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine(ex);
            return 1;
        }
    }

    private static bool TryNeutralizeOutput(Action submitNeutral)
    {
        try
        {
            submitNeutral();
            return true;
        }
        catch (Exception error)
        {
            Console.Error.WriteLine("Neutral XInput state submission failed: " + error.GetType().Name);
            return false;
        }
    }

    private static int RestoreHidHideOnly(string statePath, string appPath)
    {
        try
        {
            if (!new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator))
                throw new UnauthorizedAccessException("Die HidHide-Wiederherstellung benötigt Administratorrechte.");
            HidHideMask.EnsureHelperRuntimeIsProtected();
            HidHideMask.EnsureControllerHubAppPathIsProtected(appPath);
            if (!Path.IsPathFullyQualified(statePath))
                throw new InvalidOperationException("Der Wiederherstellungspfad ist ungültig.");
            var status = HidHideMask.Disable(statePath);
            if (File.Exists(statePath))
                throw new InvalidOperationException("HidHide-Wiederherstellung ist nicht bestätigt: Wiederherstellungsdatei besteht weiterhin.");
            Console.WriteLine(status);
            return 0;
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine("HIDHIDE_RESTORE_FAILED: " + ex);
            return 1;
        }
    }

    private static int VerifyHidHideInstaller(string installerPath)
    {
        try
        {
            HidHideSetup.VerifyInstaller(installerPath);
            Console.WriteLine("Official HidHide installer SHA-256 verified.");
            return 0;
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine(ex.GetType().Name + ": " + ex.Message);
            return 1;
        }
    }

    private static int InstallHidHideOnly(string installerPath, string appPath)
    {
        try
        {
            if (!new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator))
                throw new UnauthorizedAccessException("Die HidHide-Installation benötigt Administratorrechte.");
            HidHideMask.EnsureHelperRuntimeIsProtected();
            HidHideMask.EnsureControllerHubAppPathIsProtected(appPath);
            // The installer is executed elevated. Validate its exact on-disk
            // location and every parent ACL/reparse boundary before hashing
            // and launching it; a caller-supplied path must not cross the UAC
            // boundary from a user-writable directory.
            HidHideMask.EnsureControllerHubAppPathIsProtected(installerPath);
            var result = HidHideSetup.Install(installerPath);
            Console.WriteLine(result);
            return result.Contains("Neustart", StringComparison.OrdinalIgnoreCase) ? 3010 : 0;
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine(ex.GetType().Name + ": " + ex.Message);
            return 1;
        }
    }

    private static int UninstallDriverOnly(string uninstallerPath, string appPath)
    {
        try
        {
            if (!new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator))
                throw new UnauthorizedAccessException("Die HIDMaestro-Deinstallation benötigt Administratorrechte.");
            HidHideMask.EnsureHelperRuntimeIsProtected();
            HidHideMask.EnsureControllerHubAppPathIsProtected(appPath);

            // Never let this elevated broker execute an arbitrary path supplied
            // by its caller. The bundled uninstaller must live below the same
            // protected installation directory as the verified Controller Hub
            // executable, and its own file/parent ACLs must be protected too.
            var appDirectory = Path.GetDirectoryName(Path.GetFullPath(appPath))
                ?? throw new InvalidOperationException("Controller-Hub-Installationsverzeichnis ist ungültig.");
            var resourceRoot = Path.Combine(appDirectory, "resources")
                .TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar)
                + Path.DirectorySeparatorChar;
            var fullUninstallerPath = Path.GetFullPath(uninstallerPath);
            if (!fullUninstallerPath.StartsWith(resourceRoot, StringComparison.OrdinalIgnoreCase))
                throw new UnauthorizedAccessException("HIDMaestro-Uninstaller muss aus dem geschützten Controller-Hub-Ressourcenordner stammen.");
            HidHideMask.EnsureControllerHubAppPathIsProtected(fullUninstallerPath);

            var installerDirectory = Path.GetDirectoryName(fullUninstallerPath)
                ?? throw new InvalidOperationException("Uninstaller-Verzeichnis ist ungültig.");
            var expected = Path.GetFullPath(Path.Combine(installerDirectory, "HIDMaestroUninstall.exe"));
            if (!string.Equals(Path.GetFullPath(fullUninstallerPath), expected, StringComparison.OrdinalIgnoreCase) ||
                !File.Exists(expected) ||
                (File.GetAttributes(expected) & FileAttributes.ReparsePoint) != 0)
                throw new InvalidOperationException("HIDMaestro-Uninstaller ist ungültig oder nicht vertrauenswürdig.");

            using var process = Process.Start(new ProcessStartInfo
            {
                FileName = expected,
                UseShellExecute = false,
                WorkingDirectory = installerDirectory,
                CreateNoWindow = true
            }) ?? throw new InvalidOperationException("HIDMaestro-Uninstaller konnte nicht gestartet werden.");
            if (!process.WaitForExit(120000))
            {
                try { process.Kill(true); } catch { }
                throw new TimeoutException("HIDMaestro-Uninstaller hat nach 120 Sekunden nicht geantwortet.");
            }
            if (process.ExitCode != 0)
                throw new InvalidOperationException($"HIDMaestro-Uninstaller meldet Exitcode {process.ExitCode}.");
            Console.WriteLine("HIDMaestro-Deinstallation wurde abgeschlossen.");
            return 0;
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine(ex.GetType().Name + ": " + ex.Message);
            return 1;
        }
    }

    private static int InstallDriverOnly(string appPath)
    {
        try
        {
            if (!new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator))
                throw new UnauthorizedAccessException("Der HIDMaestro-Treiber benötigt Administratorrechte.");
            HidHideMask.EnsureHelperRuntimeIsProtected();
            HidHideMask.EnsureControllerHubAppPathIsProtected(appPath);
            using var context = new HMContext();
            context.LoadDefaultProfiles();
            // HIDMaestro performs the authoritative installed-driver comparison
            // under its machine-wide deploy lock. It reports Installed,
            // AlreadyCurrent, Upgraded or KeptNewer and never downgrades.
            context.InstallDriver();
            var outcome = context.LastDriverInstall
                ?? throw new InvalidOperationException("HIDMaestro hat kein Installationsergebnis zurückgegeben.");

            // Do not report success based only on InstallDriver() returning.
            // Re-open the SDK context so the post-deployment check reads the
            // installed machine state rather than relying on cached preflight state.
            using var verification = new HMContext();
            verification.LoadDefaultProfiles();
            if (!verification.IsDriverInstalled)
                throw new InvalidOperationException(
                    "HIDMaestro meldet nach dem Installationslauf weiterhin keinen installierten Treiber. " +
                    "Prüfe Windows-Geräte-Manager und den HIDMaestro-Installer.");

            Console.WriteLine("HIDMaestro SDK: " + typeof(HMContext).Assembly.GetName().Version);
            Console.WriteLine("Treiberstatus: " + outcome);
            Console.WriteLine("Nachprüfung: Treiberinstallation wird vom HIDMaestro-SDK erkannt.");
            return 0;
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine(ex.GetType().Name + ": " + ex.Message);
            return 1;
        }
    }

    internal sealed record MappingConfiguration(float LeftDeadzone, float RightDeadzone, bool InvertX, bool InvertY);

    private static string ReadPipeLine(Stream pipe, int maximumLength)
    {
        var bytes = new List<byte>(64);
        while (bytes.Count < maximumLength)
        {
            var value = pipe.ReadByte();
            if (value < 0) throw new EndOfStreamException("Die Profilkonfiguration wurde nicht vollständig übertragen.");
            if (value == '\n') return Encoding.UTF8.GetString(bytes.ToArray()).TrimEnd('\r');
            bytes.Add((byte)value);
        }
        throw new InvalidDataException("Die Profilkonfiguration ist zu lang.");
    }

    private static MappingConfiguration ParseMappingConfiguration(string line) =>
        ParseMappingConfiguration(line, out _);

    private static MappingConfiguration ParseMappingConfiguration(string line, out ulong? generation)
    {
        var parts = line.Split(':');
        var hasGeneration = parts.Length == 6;
        generation = null;
        var offset = hasGeneration ? 1 : 0;
        if ((parts.Length != 5 && parts.Length != 6) || parts[0] != "CONFIG" ||
            (hasGeneration && !ulong.TryParse(parts[1], NumberStyles.None, CultureInfo.InvariantCulture, out _)) ||
            !float.TryParse(parts[1 + offset], NumberStyles.Float, CultureInfo.InvariantCulture, out var left) ||
            !float.TryParse(parts[2 + offset], NumberStyles.Float, CultureInfo.InvariantCulture, out var right) ||
            (parts[3 + offset] != "0" && parts[3 + offset] != "1") ||
            (parts[4 + offset] != "0" && parts[4 + offset] != "1") ||
            !float.IsFinite(left) || !float.IsFinite(right) ||
            left < 0 || left > 0.95f || right < 0 || right > 0.95f)
            throw new InvalidDataException("Ungültige Deadzone-/Achsenkonfiguration.");
        if (hasGeneration)
            generation = ulong.Parse(parts[1], NumberStyles.None, CultureInfo.InvariantCulture);
        return new MappingConfiguration(left, right, parts[3 + offset] == "1", parts[4 + offset] == "1");
    }

    private static void WritePipeLine(Stream pipe, string message)
    {
        var bytes = Encoding.UTF8.GetBytes(message + "\n");
        lock (pipe)
        {
            pipe.Write(bytes);
            pipe.Flush();
        }
    }

    private static HMGamepadState NeutralState(HMProfile profile) => new()
    {
        Axes = HMGamepadStateHelpers.StandardAxes(profile),
        Buttons = HMButton.None,
        Hat = HMHat.None
    };

    private static bool TryParseOutputProofRequest(string request, out ulong generation)
    {
        generation = 0;
        var parts = request.Split(':');
        return parts.Length == 2 &&
            parts[0] == "VERIFY_OUTPUT" &&
            ulong.TryParse(parts[1], NumberStyles.None, CultureInfo.InvariantCulture, out generation) &&
            generation > 0;
    }

    // A manually requested challenge submits a short A/B/X sequence through
    // this exact HIDMaestro controller instance and looks for the same sequence
    // through Windows XInput. It never runs during ordinary startup or routing.
    // The caller must only invoke it from a safe menu because the virtual pad
    // briefly emits synthetic button presses.
    private static string RunVirtualOutputProof(Action<HMGamepadState> submitState, HMProfile profile, int transportIndex)
    {
        // First prove that the exact XUSB companion created by this active
        // HIDMaestro controller is present and started in the Windows PnP tree.
        // XInputGetState itself exposes slots, not their PnP instance IDs.
        if (!TryVerifyHidMaestroXusbDevice(transportIndex, out var deviceFailure))
            return "FAIL:" + deviceFailure;

        var module = LoadLibraryExW("xinput1_4.dll", IntPtr.Zero, LoadLibrarySearchSystem32);
        if (module == IntPtr.Zero)
            return "FAIL:xinput-api-unavailable";
        try
        {
            var symbol = GetProcAddress(module, "XInputGetState");
            if (symbol == IntPtr.Zero)
                return "FAIL:xinput-api-unavailable";
            var getState = System.Runtime.InteropServices.Marshal.GetDelegateForFunctionPointer<XInputGetStateDelegate>(symbol);
            var candidateSlots = new HashSet<uint> { 0, 1, 2, 3 };
            var challenge = new (byte FaceMask, ushort XInputButtons)[]
            {
                (0x20, 0x1000), // DualSense Cross -> XInput A
                (0x40, 0x2000), // DualSense Circle -> XInput B
                (0x10, 0x4000)  // DualSense Square -> XInput X
            };
            var mapping = new MappingConfiguration(0.08f, 0.08f, false, false);

            try
            {
                submitState(NeutralState(profile));
                System.Threading.Thread.Sleep(60);
                foreach (var phase in challenge)
                {
                    var report = new byte[ReportLength];
                    report[0] = 0x01;
                    report[1] = report[2] = report[3] = report[4] = 128;
                    report[8] = (byte)(0x08 | phase.FaceMask);
                    var mapped = MapDualSenseReport(report, profile, mapping);
                    if (!mapped.HasValue)
                        return "FAIL:challenge-state-invalid";
                    submitState(mapped.Value);

                    var matchingSlots = new HashSet<uint>();
                    var deadline = System.Diagnostics.Stopwatch.StartNew();
                    while (deadline.ElapsedMilliseconds < 600)
                    {
                        for (uint slot = 0; slot < 4; slot++)
                        {
                            var result = getState(slot, out var state);
                            if (result == 0 && state.Gamepad.Buttons == phase.XInputButtons &&
                                state.Gamepad.LeftTrigger == 0 && state.Gamepad.RightTrigger == 0)
                                matchingSlots.Add(slot);
                        }
                        if (matchingSlots.Count > 0) break;
                        System.Threading.Thread.Sleep(10);
                    }
                    candidateSlots.IntersectWith(matchingSlots);
                    if (candidateSlots.Count == 0)
                        return "FAIL:challenge-not-observed";
                }

                if (candidateSlots.Count != 1)
                    return "FAIL:multiple-xinput-slots-matched";
                if (!TryVerifyHidMaestroXusbDevice(transportIndex, out deviceFailure))
                    return "FAIL:" + deviceFailure;
                return "PASS:" + candidateSlots.Single().ToString(CultureInfo.InvariantCulture);
            }
            catch
            {
                return "FAIL:challenge-error";
            }
            finally
            {
                // Always return the virtual pad to neutral, including timeout/error paths.
                submitState(NeutralState(profile));
            }
        }
        finally
        {
            FreeLibrary(module);
        }
    }

    private static bool TryParseXInputRumble(ReadOnlySpan<byte> payload, out byte leftMotor, out byte rightMotor)
    {
        leftMotor = 0;
        rightMotor = 0;
        if (payload.Length < 4) return false;
        leftMotor = payload[2];
        rightMotor = payload[3];
        return true;
    }

    internal static HMGamepadState? MapDualSenseReport(
        byte[] report, HMProfile profile, MappingConfiguration mapping)
    {
        if (report.Length != ReportLength || report[0] != 0x01) return null;
        // USB report byte 0 is the report ID. Button payload starts at
        // wire byte 8 (payload byte 7), matching the Rust USB parser.
        // wire byte 8 = D-pad/face buttons, byte 9 = shoulders/system,
        // byte 10 = PS/touchpad/mute.
        var face = report[8];
        var shoulder = report[9];
        var special = report[10];
        var buttons = HMButton.None;
        if ((face & 0x20) != 0) buttons |= HMButton.A;
        if ((face & 0x40) != 0) buttons |= HMButton.B;
        if ((face & 0x10) != 0) buttons |= HMButton.X;
        if ((face & 0x80) != 0) buttons |= HMButton.Y;
        if ((shoulder & 0x01) != 0) buttons |= HMButton.LeftBumper;
        if ((shoulder & 0x02) != 0) buttons |= HMButton.RightBumper;
        // Standard DualSense-to-XInput mapping: Create maps to Xbox View/Back.
        // Touchpad click is intentionally not mapped to avoid duplicate View presses.
        if ((shoulder & 0x10) != 0) buttons |= HMButton.Back; // Create -> Xbox View/Back
        if ((shoulder & 0x20) != 0) buttons |= HMButton.Start; // Options
        if ((shoulder & 0x40) != 0) buttons |= HMButton.LeftStick; // L3
        if ((shoulder & 0x80) != 0) buttons |= HMButton.RightStick; // R3
        if ((special & 0x01) != 0) buttons |= HMButton.Guide; // PS
        

        var hat = (report[8] & 0x0f) switch
        {
            0 => HMHat.North, 1 => HMHat.NorthEast, 2 => HMHat.East,
            3 => HMHat.SouthEast, 4 => HMHat.South, 5 => HMHat.SouthWest,
            6 => HMHat.West, 7 => HMHat.NorthWest, _ => HMHat.None
        };

        return new HMGamepadState
        {
            Axes = HMGamepadStateHelpers.StandardAxes(
                profile,
                leftStickX: NormalizeStick(report[1], mapping.LeftDeadzone, mapping.InvertX),
                leftStickY: NormalizeStick(report[2], mapping.LeftDeadzone, mapping.InvertY),
                rightStickX: NormalizeStick(report[3], mapping.RightDeadzone, mapping.InvertX),
                rightStickY: NormalizeStick(report[4], mapping.RightDeadzone, mapping.InvertY),
                leftTrigger: report[5] / 255.0f,
                rightTrigger: report[6] / 255.0f),
            Buttons = buttons,
            Hat = hat
        };
    }

    private static float NormalizeStick(byte raw, float deadzone, bool invert)
    {
        var value = (raw - 127.5f) / 127.5f;
        if (invert) value = -value;
        var magnitude = Math.Abs(value);
        value = magnitude <= deadzone ? 0 : Math.Sign(value) * ((magnitude - deadzone) / (1.0f - deadzone));
        return Math.Clamp((value + 1.0f) * 0.5f, 0.0f, 1.0f);
    }

    [System.Runtime.InteropServices.DllImport("kernel32.dll", EntryPoint = "WaitNamedPipeW", CharSet = System.Runtime.InteropServices.CharSet.Unicode, SetLastError = true)]
    [return: System.Runtime.InteropServices.MarshalAs(System.Runtime.InteropServices.UnmanagedType.Bool)]
    private static extern bool WaitNamedPipeNative(string pipeName, uint timeoutMs);

    [System.Runtime.InteropServices.DllImport("kernel32.dll", EntryPoint = "CreateFileW", CharSet = System.Runtime.InteropServices.CharSet.Unicode, SetLastError = true)]
    private static extern Microsoft.Win32.SafeHandles.SafeFileHandle CreateFileNative(
        string fileName,
        uint desiredAccess,
        uint shareMode,
        IntPtr securityAttributes,
        uint creationDisposition,
        uint flagsAndAttributes,
        IntPtr templateFile);

    [System.Runtime.InteropServices.DllImport("kernel32.dll", EntryPoint = "WriteFile", SetLastError = true)]
    [return: System.Runtime.InteropServices.MarshalAs(System.Runtime.InteropServices.UnmanagedType.Bool)]
    private static extern bool WriteFileNative(
        Microsoft.Win32.SafeHandles.SafeFileHandle handle,
        byte[] buffer,
        uint bytesToWrite,
        out uint bytesWritten,
        IntPtr overlapped);

    [System.Runtime.InteropServices.DllImport("kernel32.dll", EntryPoint = "ReadFile", SetLastError = true)]
    [return: System.Runtime.InteropServices.MarshalAs(System.Runtime.InteropServices.UnmanagedType.Bool)]
    private static extern bool ReadFileNative(
        Microsoft.Win32.SafeHandles.SafeFileHandle handle,
        byte[] buffer,
        uint bytesToRead,
        out uint bytesRead,
        IntPtr overlapped);

    private static int RunPipeSelfTestClient(string pipeName)
    {
        const uint GenericRead = 0x80000000;
        const uint GenericWrite = 0x40000000;
        const uint OpenExisting = 3;

        try
        {
            var pipePath = BuildPipePath(pipeName);
            // Match the production Rust client: a zero-timeout availability probe
            // followed by CreateFileW with read/write access and share mode zero.
            if (!WaitNamedPipeNative(pipePath, 0))
            {
                var error = System.Runtime.InteropServices.Marshal.GetLastWin32Error();
                return Fail("Native WaitNamedPipeW self-test failed (Win32 " + error + ").");
            }

            using var client = CreateFileNative(
                pipePath,
                GenericRead | GenericWrite,
                0,
                IntPtr.Zero,
                OpenExisting,
                0,
                IntPtr.Zero);
            if (client.IsInvalid)
            {
                var error = System.Runtime.InteropServices.Marshal.GetLastWin32Error();
                return Fail("Native CreateFileW self-test failed (Win32 " + error + ").");
            }

            var request = new byte[] { 0xA5 };
            if (!WriteFileNative(client, request, 1, out var bytesWritten, IntPtr.Zero) || bytesWritten != 1)
            {
                var error = System.Runtime.InteropServices.Marshal.GetLastWin32Error();
                return Fail("Native WriteFile self-test failed (Win32 " + error + ").");
            }

            var response = new byte[1];
            if (!ReadFileNative(client, response, 1, out var bytesRead, IntPtr.Zero) || bytesRead != 1)
            {
                var error = System.Runtime.InteropServices.Marshal.GetLastWin32Error();
                return Fail("Native ReadFile self-test failed (Win32 " + error + ").");
            }
            if (response[0] != 0x5A) return Fail("Native cross-process named-pipe reply byte was incorrect.");
            return 0;
        }
        catch (Exception error)
        {
            return Fail("Native cross-process named-pipe client failed: " + error.GetType().Name + ": " + error.Message);
        }
    }

    private const uint TokenDuplicate = 0x0002;
    private const uint TokenAssignPrimary = 0x0001;
    private const uint TokenAdjustDefault = 0x0080;
    private const int TokenIntegrityLevelClass = 25;
    private const uint SeGroupIntegrity = 0x00000020;
    private const uint MediumIntegrityRid = 0x2000;
    private const uint SecurityImpersonation = 2;
    private const int TokenPrimary = 1;
    private const uint CreateNoWindow = 0x08000000;
    private const uint WaitObject0 = 0;
    private const uint WaitTimeout = 0x102;
    private const uint Infinite = 0xFFFFFFFF;

    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    private struct NativeTokenMandatoryLabel
    {
        public IntPtr LabelSid;
        public uint Attributes;
    }

    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential, CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
    private struct NativeStartupInfo
    {
        public uint cb;
        public string? lpReserved;
        public string? lpDesktop;
        public string? lpTitle;
        public uint dwX;
        public uint dwY;
        public uint dwXSize;
        public uint dwYSize;
        public uint dwXCountChars;
        public uint dwYCountChars;
        public uint dwFillAttribute;
        public uint dwFlags;
        public short wShowWindow;
        public short cbReserved2;
        public IntPtr lpReserved2;
        public IntPtr hStdInput;
        public IntPtr hStdOutput;
        public IntPtr hStdError;
    }

    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    private struct NativeProcessInformation
    {
        public IntPtr hProcess;
        public IntPtr hThread;
        public uint dwProcessId;
        public uint dwThreadId;
    }

    [System.Runtime.InteropServices.DllImport("advapi32.dll", SetLastError = true)]
    private static extern bool DuplicateTokenEx(
        Microsoft.Win32.SafeHandles.SafeAccessTokenHandle existingToken,
        uint desiredAccess,
        IntPtr tokenAttributes,
        uint impersonationLevel,
        int tokenType,
        out Microsoft.Win32.SafeHandles.SafeAccessTokenHandle newToken);

    [System.Runtime.InteropServices.DllImport("advapi32.dll", SetLastError = true)]
    private static extern bool SetTokenInformation(
        Microsoft.Win32.SafeHandles.SafeAccessTokenHandle tokenHandle,
        int tokenInformationClass,
        IntPtr tokenInformation,
        int tokenInformationLength);

    [System.Runtime.InteropServices.DllImport("advapi32.dll", EntryPoint = "ConvertStringSidToSidW", CharSet = System.Runtime.InteropServices.CharSet.Unicode, SetLastError = true)]
    [return: System.Runtime.InteropServices.MarshalAs(System.Runtime.InteropServices.UnmanagedType.Bool)]
    private static extern bool ConvertStringSidToSid(string stringSid, out IntPtr sid);

    [System.Runtime.InteropServices.DllImport("advapi32.dll", SetLastError = true)]
    private static extern uint GetLengthSid(IntPtr sid);

    [System.Runtime.InteropServices.DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr LocalFree(IntPtr memory);

    [System.Runtime.InteropServices.DllImport("advapi32.dll", EntryPoint = "CreateProcessWithTokenW", CharSet = System.Runtime.InteropServices.CharSet.Unicode, SetLastError = true)]
    [return: System.Runtime.InteropServices.MarshalAs(System.Runtime.InteropServices.UnmanagedType.Bool)]
    private static extern bool CreateProcessWithToken(
        Microsoft.Win32.SafeHandles.SafeAccessTokenHandle token,
        uint logonFlags,
        string? applicationName,
        System.Text.StringBuilder commandLine,
        uint creationFlags,
        IntPtr environment,
        string? currentDirectory,
        ref NativeStartupInfo startupInfo,
        out NativeProcessInformation processInformation);

    [System.Runtime.InteropServices.DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint WaitForSingleObject(IntPtr handle, uint milliseconds);

    [System.Runtime.InteropServices.DllImport("kernel32.dll", SetLastError = true)]
    [return: System.Runtime.InteropServices.MarshalAs(System.Runtime.InteropServices.UnmanagedType.Bool)]
    private static extern bool GetExitCodeProcess(IntPtr process, out uint exitCode);

    [System.Runtime.InteropServices.DllImport("kernel32.dll", SetLastError = true)]
    [return: System.Runtime.InteropServices.MarshalAs(System.Runtime.InteropServices.UnmanagedType.Bool)]
    private static extern bool CloseHandle(IntPtr handle);

    private static uint GetCurrentIntegrityLevelRid()
    {
        using var process = Process.GetCurrentProcess();
        if (!OpenProcessToken(process.Handle, TokenQuery, out var token))
            throw new System.ComponentModel.Win32Exception(
                System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                "Prozess-Token für Integritätsstufenprüfung konnte nicht geöffnet werden.");
        using (token)
        {
            GetTokenInformation(token, TokenIntegrityLevelClass, IntPtr.Zero, 0, out var required);
            var sizingError = System.Runtime.InteropServices.Marshal.GetLastWin32Error();
            if (required <= 0)
                throw new System.ComponentModel.Win32Exception(sizingError, "Größe des Integrity-Level-Tokens konnte nicht ermittelt werden.");
            var buffer = System.Runtime.InteropServices.Marshal.AllocHGlobal(required);
            try
            {
                if (!GetTokenInformation(token, TokenIntegrityLevelClass, buffer, required, out _))
                    throw new System.ComponentModel.Win32Exception(
                        System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                        "Integrity-Level des Prozess-Tokens konnte nicht gelesen werden.");
                var label = System.Runtime.InteropServices.Marshal.PtrToStructure<NativeTokenMandatoryLabel>(buffer);
                var subAuthorityCount = System.Runtime.InteropServices.Marshal.ReadByte(label.LabelSid, 1);
                var ridPointer = System.IntPtr.Add(
                    label.LabelSid, 8 + ((subAuthorityCount - 1) * 4));
                return unchecked((uint)System.Runtime.InteropServices.Marshal.ReadInt32(ridPointer));
            }
            finally { System.Runtime.InteropServices.Marshal.FreeHGlobal(buffer); }
        }
    }

    private static string QuoteWindowsArgument(string value)
    {
        if (value.Length > 0 && !value.Any(char.IsWhiteSpace) && !value.Contains('"')) return value;
        var builder = new StringBuilder("\"");
        var backslashes = 0;
        foreach (var character in value)
        {
            if (character == '\\') { backslashes++; continue; }
            if (character == '"')
            {
                builder.Append('\\', (backslashes * 2) + 1);
                builder.Append('"');
                backslashes = 0;
                continue;
            }
            builder.Append('\\', backslashes);
            backslashes = 0;
            builder.Append(character);
        }
        builder.Append('\\', backslashes * 2);
        builder.Append('"');
        return builder.ToString();
    }

    private static bool? SelfTestNativePipeAcrossIntegrityLevels()
    {
        var currentRid = GetCurrentIntegrityLevelRid();
        if (currentRid < 0x3000)
        {
            Console.WriteLine($"PIPE_MEDIUM_IL_TEST SKIPPED reason=server-not-high currentIntegrityRid=0x{currentRid:X}");
            return null;
        }

        using var process = Process.GetCurrentProcess();
        if (!OpenProcessToken(process.Handle, TokenQuery | TokenDuplicate | TokenAssignPrimary | TokenAdjustDefault, out var sourceToken))
            throw new System.ComponentModel.Win32Exception(
                System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                "Erhöhtes Prozess-Token für Medium-IL-Test konnte nicht geöffnet werden.");
        using (sourceToken)
        {
            if (!DuplicateTokenEx(
                    sourceToken,
                    TokenQuery | TokenDuplicate | TokenAssignPrimary | TokenAdjustDefault,
                    IntPtr.Zero,
                    SecurityImpersonation,
                    TokenPrimary,
                    out var mediumToken))
                throw new System.ComponentModel.Win32Exception(
                    System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                    "Primäres Test-Token konnte nicht dupliziert werden.");
            using (mediumToken)
            {
                if (!ConvertStringSidToSid("S-1-16-8192", out var mediumSid))
                    throw new System.ComponentModel.Win32Exception(
                        System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                        "Medium-Integrity-SID konnte nicht erstellt werden.");
                try
                {
                    var sidLength = checked((int)GetLengthSid(mediumSid));
                    if (sidLength <= 0) throw new InvalidOperationException("Medium-Integrity-SID hat eine ungültige Länge.");
                    var labelSize = System.Runtime.InteropServices.Marshal.SizeOf<NativeTokenMandatoryLabel>();
                    var labelBuffer = System.Runtime.InteropServices.Marshal.AllocHGlobal(labelSize + sidLength);
                    try
                    {
                        var embeddedSid = System.IntPtr.Add(labelBuffer, labelSize);
                        var sidBytes = new byte[sidLength];
                        System.Runtime.InteropServices.Marshal.Copy(mediumSid, sidBytes, 0, sidLength);
                        System.Runtime.InteropServices.Marshal.Copy(sidBytes, 0, embeddedSid, sidLength);
                        System.Runtime.InteropServices.Marshal.StructureToPtr(
                            new NativeTokenMandatoryLabel { LabelSid = embeddedSid, Attributes = SeGroupIntegrity },
                            labelBuffer, false);
                        if (!SetTokenInformation(mediumToken, TokenIntegrityLevelClass, labelBuffer, labelSize + sidLength))
                            throw new System.ComponentModel.Win32Exception(
                                System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                                "Test-Token konnte nicht auf Medium Integrity gesetzt werden.");
                    }
                    finally { System.Runtime.InteropServices.Marshal.FreeHGlobal(labelBuffer); }
                }
                finally { LocalFree(mediumSid); }

                var pipeName = "controllerhub-medium-il-" + Guid.NewGuid().ToString("N");
                var currentSid = WindowsIdentity.GetCurrent().User
                    ?? throw new InvalidOperationException("Current user SID is unavailable.");
                var security = new PipeSecurity();
                security.SetAccessRule(new PipeAccessRule(currentSid, PipeAccessRights.ReadWrite, AccessControlType.Allow));
                using var server = CreatePipeServer(pipeName, security);
                using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(15));
                var connection = server.WaitForConnectionAsync(timeout.Token);

                var executable = Environment.ProcessPath
                    ?? throw new InvalidOperationException("Executable path unavailable for Medium-IL child.");
                var args = new List<string>();
                if (string.Equals(Path.GetFileNameWithoutExtension(executable), "dotnet", StringComparison.OrdinalIgnoreCase))
                {
                    var helperAssembly = Path.Combine(AppContext.BaseDirectory, "ControllerHubInputBridge.dll");
                    if (!File.Exists(helperAssembly))
                        throw new FileNotFoundException("Helper assembly for Medium-IL test was not found.", helperAssembly);
                    args.Add(helperAssembly);
                }
                args.Add("--pipe-self-test-client");
                args.Add(pipeName);
                var commandLine = new StringBuilder(QuoteWindowsArgument(executable) + " " +
                    string.Join(" ", args.Select(QuoteWindowsArgument)));
                var startup = new NativeStartupInfo { cb = (uint)System.Runtime.InteropServices.Marshal.SizeOf<NativeStartupInfo>() };
                if (!CreateProcessWithToken(
                        mediumToken, 0, executable, commandLine, CreateNoWindow,
                        IntPtr.Zero, AppContext.BaseDirectory, ref startup, out var child))
                {
                    var error = System.Runtime.InteropServices.Marshal.GetLastWin32Error();
                    // Hosted Windows runners commonly do not grant SeImpersonatePrivilege
                    // to the job token. Win32 5 here means the test harness cannot create
                    // its synthetic Medium-IL child; it says nothing about named-pipe ACLs.
                    // Report this as SKIPPED rather than failing an otherwise valid build,
                    // and never report the integrity-level handshake as passed.
                    if (error == 5)
                    {
                        Console.WriteLine(
                            "PIPE_MEDIUM_IL_TEST SKIPPED reason=CreateProcessWithTokenW-access-denied win32=5 requiredPrivilege=SeImpersonatePrivilege");
                        return null;
                    }
                    throw new System.ComponentModel.Win32Exception(
                        error,
                        "Medium-IL-Testprozess konnte nicht gestartet werden (CreateProcessWithTokenW, Win32=" + error + ").");
                }

                try
                {
                    connection.GetAwaiter().GetResult();
                    if (!GetNamedPipeClientProcessId(server.SafePipeHandle, out var clientPid) || clientPid != child.dwProcessId)
                        throw new InvalidOperationException("Medium-IL-Named-Pipe-Client-PID stimmt nicht mit dem gestarteten Prozess überein.");
                    if (server.ReadByte() != 0xA5)
                        throw new InvalidOperationException("Medium-IL-Named-Pipe-Request-Byte stimmt nicht.");
                    server.WriteByte(0x5A);
                    server.Flush();
                    var waitResult = WaitForSingleObject(child.hProcess, 15000);
                    if (waitResult == WaitTimeout)
                        throw new TimeoutException("Medium-IL-Client hat innerhalb von 15 Sekunden nicht beendet.");
                    if (waitResult != WaitObject0)
                        throw new System.ComponentModel.Win32Exception(
                            System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                            "Warten auf Medium-IL-Client ist fehlgeschlagen.");
                    if (!GetExitCodeProcess(child.hProcess, out var exitCode))
                        throw new System.ComponentModel.Win32Exception(
                            System.Runtime.InteropServices.Marshal.GetLastWin32Error(),
                            "Exit-Code des Medium-IL-Clients konnte nicht gelesen werden.");
                    if (exitCode != 0)
                        throw new InvalidOperationException("Medium-IL-Client meldete Fehlercode " + exitCode + ".");
                    Console.WriteLine($"PIPE_MEDIUM_IL_TEST passed serverIntegrityRid=0x{currentRid:X} clientPid={child.dwProcessId}");
                    return true;
                }
                finally
                {
                    CloseHandle(child.hThread);
                    CloseHandle(child.hProcess);
                }
            }
        }
    }

    private static bool SelfTestNativePipeAcrossProcesses()
    {
        var pipeName = "controllerhub-selftest-" + Guid.NewGuid().ToString("N");
        var sid = WindowsIdentity.GetCurrent().User ?? throw new InvalidOperationException("Current user SID is unavailable.");
        var security = new PipeSecurity();
        security.SetAccessRule(new PipeAccessRule(sid, PipeAccessRights.ReadWrite, AccessControlType.Allow));
        using var server = CreatePipeServer(pipeName, security);
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        var connection = server.WaitForConnectionAsync(timeout.Token);
        var executable = Environment.ProcessPath ?? throw new InvalidOperationException("Executable path unavailable.");
        using var child = new Process();
        child.StartInfo = new ProcessStartInfo(executable) { UseShellExecute = false, CreateNoWindow = true };
        // Under dotnet run, ProcessPath is dotnet.exe; it must receive the
        // helper assembly path before the private self-test command.
        if (string.Equals(Path.GetFileNameWithoutExtension(executable), "dotnet", StringComparison.OrdinalIgnoreCase))
        {
            var helperAssembly = Path.Combine(AppContext.BaseDirectory, "ControllerHubInputBridge.dll");
            if (!File.Exists(helperAssembly))
                throw new FileNotFoundException("Helper assembly for the cross-process self-test was not found.", helperAssembly);
            child.StartInfo.ArgumentList.Add(helperAssembly);
        }
        child.StartInfo.ArgumentList.Add("--pipe-self-test-client");
        child.StartInfo.ArgumentList.Add(pipeName);
        if (!child.Start()) throw new InvalidOperationException("Client process did not start.");
        try
        {
            connection.GetAwaiter().GetResult();
            if (!GetNamedPipeClientProcessId(server.SafePipeHandle, out var clientPid) || clientPid != (uint)child.Id)
                throw new InvalidOperationException("Named-pipe client PID did not match the spawned process.");
            if (server.ReadByte() != 0xA5) throw new InvalidOperationException("Request byte mismatch.");
            server.WriteByte(0x5A);
            server.Flush();
            if (!child.WaitForExit(5000)) throw new TimeoutException("Client process did not exit.");
            if (child.ExitCode != 0) throw new InvalidOperationException("Client process returned exit code " + child.ExitCode + ".");
            Console.WriteLine("PIPE_CROSS_PROCESS_TEST passed serverPid=" + Environment.ProcessId + " clientPid=" + child.Id);
            return true;
        }
        finally { if (!child.HasExited) child.Kill(entireProcessTree: true); }
    }

    private static int RunSelfTests()
    {
        if (!HidHideMask.SelfTestCorruptRecoveryState())
            return Fail("Beschädigte HidHide-Wiederherstellungsdaten wurden nicht sicher beibehalten.");
        if (!HidHideMask.SelfTestLegacyRecoveryStateDefaultsRestartPaths())
            return Fail("Ältere HidHide-Recovery-Journale ohne Geräte-Neustartliste werden nicht kompatibel geladen.");
        if (!HidHideMask.SelfTestWritePermissionMaskIgnoresReadOnlyRights())
            return Fail("HidHide-ACL-Prüfung klassifiziert reine Lese-/Ausführungsrechte fälschlich als Schreibzugriff.");
        if (!HidHideMask.SelfTestRejectsUnprotectedRecoveryDirectory())
            return Fail("HidHide-Recovery akzeptiert ein ungeschütztes Verzeichnis.");
        if (!HidHideMask.SelfTestRejectsOversizedRecoveryState())
            return Fail("HidHide-Recovery akzeptiert einen übergroßen Datensatz.");
        if (!HidHideMask.SelfTestRejectsUnprotectedAppPath())
            return Fail("Der erhöhte Helper akzeptiert eine App außerhalb von Program Files.");
        if (!HidHideMask.SelfTestRejectsUnprotectedInstallerPath())
            return Fail("Der erhöhte Helper akzeptiert einen HidHide-Installer aus einem benutzerbeschreibbaren Pfad.");
        if (!HidHideSetup.IsRebootRequired(3010) ||
            !HidHideSetup.IsRebootRequired(1641) ||
            HidHideSetup.IsRebootRequired(0) ||
            HidHideSetup.IsRebootRequired(1))
            return Fail("HidHide-Installer-Rebootcodes werden falsch klassifiziert.");
        if (!TryGetExpectedClientPid("controllerhub-xinput-123-456789", out var expectedPid) || expectedPid != 123 ||
            TryGetExpectedClientPid("controllerhub-xinput-invalid-456789", out _))
            return Fail("Helper-Pipe akzeptiert keine eindeutige erwartete Client-Prozess-ID.");
        try
        {
            if (!SelfTestNativePipeAcrossProcesses())
                return Fail("Native named-pipe cross-process test failed.");
        }
        catch (Exception error)
        {
            return Fail("Native named-pipe cross-process test failed: " + error.GetType().Name + ": " + error.Message);
        }
        try
        {
            var mediumIntegrityResult = SelfTestNativePipeAcrossIntegrityLevels();
            if (mediumIntegrityResult == true)
                Console.WriteLine("PIPE_MEDIUM_IL_TEST passed.");
        }
        catch (Exception error)
        {
            return Fail("Medium-Integrity-Named-Pipe-Test fehlgeschlagen: " + error.GetType().Name + ": " + error.Message);
        }
        if (!HidHideMask.SelfTestDisconnectedRecoverySkipsDeviceRestart())
            return Fail("HidHide-Wiederherstellung ohne angeschlossenen Controller hat unerwartet einen Gerätestart ausgelöst.");
        if (!HidHideMask.SelfTestActivationRequiresEveryDeviceNodePresent())
            return Fail("HidHide-Aktivierung akzeptiert einen nicht bestätigten DualSense-Geräteknoten.");
        if (!HidHideMask.SelfTestGlobalCloakRestoreRequiresOwnedEntry())
            return Fail("HidHide-Recovery könnte einen globalen Filter ohne nachgewiesenen sitzungseigenen Geräteeintrag deaktivieren.");
        if (!HidHideMask.SelfTestRestoreRestartsPreExistingMaskedDevices())
            return Fail("HidHide-Recovery stellt eine vorbestehende Benutzermaskierung nicht durch Neustart aller betroffenen DualSense-Geräteknoten wieder her.");
        if (!HidHideMask.SelfTestAppListUsesExactPathMatching())
            return Fail("HidHide-App-Ausnahmen werden nicht anhand exakter Programmdateipfade geprüft.");
        if (!HidHideMask.SelfTestHidHideExceptionsIncludeElevatedHelper())
            return Fail("Der erhöhte HIDMaestro-Helper fehlt in der HidHide-Ausnahmeliste.");
        if (!HidHideMask.SelfTestAppliedConfigurationRequiresAllThreeParts())
            return Fail("HidHide-Aktivierung bestätigt nicht alle App-Ausnahmen, Geräte-Maskierungen und den globalen Filter.");
        if (!HidHideMask.SelfTestFindDualSensePathsIncludesUsbAndExcludesBluetooth())
            return Fail("HidHide-Gerätefilter hat USB- und Bluetooth-DualSense nicht sicher getrennt.");
        if (!HidHideMask.SelfTestRejectsOversizedRecoveryPathSet())
            return Fail("HidHide-Recovery akzeptiert mehr Gerätepfade als sicher wiederhergestellt werden können.");
        if (!TryParseXInputRumble(new byte[] { 0x00, 0x04, 0x64, 0xC8, 0x00 }, out var rumbleLeft, out var rumbleRight) ||
            rumbleLeft != 100 || rumbleRight != 200 ||
            TryParseXInputRumble(new byte[] { 0x00, 0x04, 0x64 }, out _, out _))
            return Fail("XInput-Rumble-Rückkanal dekodiert die Motorwerte nicht korrekt.");
        if (!TryParseOutputProofRequest("VERIFY_OUTPUT:17", out var proofGeneration) ||
            proofGeneration != 17 ||
            TryParseOutputProofRequest("VERIFY_OUTPUT:0", out _) ||
            TryParseOutputProofRequest("VERIFY_OUTPUT:not-a-number", out _) ||
            TryParseOutputProofRequest("VERIFY_OUTPUT:1:extra", out _))
            return Fail("Die Generation des virtuellen XInput-Ausgabenachweises wird nicht sicher dekodiert.");
        if (System.Runtime.InteropServices.Marshal.SizeOf<NativeXInputGamepad>() != 12 ||
            System.Runtime.InteropServices.Marshal.SizeOf<NativeXInputState>() != 16)
            return Fail("Windows-XInput-Strukturlayout ist nicht ABI-kompatibel.");
        if (BuildHidMaestroXusbDeviceInstanceId(0) != @"SWD\\HIDMAESTRO\\HM_0000" ||
            BuildHidMaestroXusbDeviceInstanceId(42) != @"SWD\\HIDMAESTRO\\HM_0042")
            return Fail("HIDMaestro-XUSB-Geräteinstanz wird nicht anhand des Transportindex gebildet.");

        using var context = new HMContext();
        context.LoadDefaultProfiles();
        var profile = context.GetProfile("xbox-360-wired");
        if (profile is null) return Fail("Xbox-360-Profil wurde nicht geladen.");

        var defaultMapping = new MappingConfiguration(0.08f, 0.08f, false, false);
        var mapping = new MappingConfiguration(0.20f, 0.30f, true, true);
        if (ParseMappingConfiguration("CONFIG:0.20:0.30:1:1") != mapping ||
            Math.Abs(NormalizeStick(128, 0.20f, false) - 0.5f) > 0.001f ||
            Math.Abs(NormalizeStick(0, 0.20f, true) - 1.0f) > 0.001f ||
            Math.Abs(NormalizeStick(255, 0.20f, true) - 0.0f) > 0.001f)
            return Fail("Profil-Deadzone oder X/Y-Invertierung wird falsch dekodiert bzw. angewendet.");
        try { _ = ParseMappingConfiguration("CONFIG:1.2:0.1:0:0"); return Fail("Ungültige Profil-Deadzone wurde akzeptiert."); }
        catch (InvalidDataException) { }
        var acknowledgedMapping = ParseMappingConfiguration("CONFIG:42:0.20:0.30:1:0", out var generation);
        if (generation != 42 || acknowledgedMapping != new MappingConfiguration(0.20f, 0.30f, true, false))
            return Fail("Profilkonfigurations-Generation wurde nicht korrekt dekodiert.");

        var report = new byte[ReportLength];
        report[0] = 0x01;
        report[7] = 0xff; // USB report sequence/reserved byte must never be treated as buttons.
        report[8] = 0x08; // Neutral D-pad hat; only byte 7 is intentionally noisy.
        var reservedByteOnly = MapDualSenseReport(report, profile, defaultMapping);
        if (!reservedByteOnly.HasValue ||
            reservedByteOnly.Value.Buttons != HMButton.None ||
            reservedByteOnly.Value.Hat != HMHat.None)
            return Fail("USB-Report-Byte 7 darf keine Button- oder D-Pad-Eingabe auslösen.");

        Array.Clear(report);
        report[0] = 0x01;
        report[1] = 0;
        report[2] = 255;
        report[3] = 128;
        report[4] = 128;
        report[5] = 255;
        report[6] = 0;
        report[8] = 0x08;

        var buttonCases = new (int Index, byte Mask, HMButton Expected)[]
        {
            (8, 0x20, HMButton.A), (8, 0x40, HMButton.B),
            (8, 0x10, HMButton.X), (8, 0x80, HMButton.Y),
            (9, 0x01, HMButton.LeftBumper), (9, 0x02, HMButton.RightBumper),
            (9, 0x10, HMButton.Back), (9, 0x20, HMButton.Start),
            (9, 0x40, HMButton.LeftStick), (9, 0x80, HMButton.RightStick),
            (10, 0x01, HMButton.Guide)
        };
        foreach (var test in buttonCases)
        {
            Array.Clear(report);
            report[0] = 0x01;
            report[8] = 0x08;
            report[test.Index] |= test.Mask;
            var mappedButton = MapDualSenseReport(report, profile, defaultMapping);
            if (!mappedButton.HasValue || mappedButton.Value.Buttons != test.Expected)
                return Fail($"Button-Mapping für {test.Expected} ist falsch.");
        }

        // Verify simultaneous presses survive as a combined bitmask rather
        // than one button overwriting another.
        Array.Clear(report);
        report[0] = 0x01;
        report[8] = (byte)(0x08 | 0x20 | 0x40);
        report[9] = (byte)(0x01 | 0x10 | 0x20 | 0x40);
        report[10] = 0x03;
        var combined = MapDualSenseReport(report, profile, defaultMapping);
        var expectedCombined = HMButton.A | HMButton.B | HMButton.LeftBumper |
            HMButton.Start | HMButton.LeftStick | HMButton.Guide | HMButton.Back;
        if (!combined.HasValue || combined.Value.Buttons != expectedCombined)
            return Fail("Kombinierte Button-Eingaben oder Touchpad-Click/View werden falsch gemappt.");

        // Touchpad click is deliberately separate from Create and does not
        // emit a second View/Back press.
        Array.Clear(report);
        report[0] = 0x01;
        report[8] = 0x08;
        report[10] = 0x02;
        var touchpadOnly = MapDualSenseReport(report, profile, defaultMapping);
        if (!touchpadOnly.HasValue || touchpadOnly.Value.Buttons != HMButton.None)
            return Fail("Touchpad-Klick darf nicht zusätzlich Create/View auslösen.");

        var dpadCases = new[]
        {
            HMHat.North, HMHat.NorthEast, HMHat.East, HMHat.SouthEast,
            HMHat.South, HMHat.SouthWest, HMHat.West, HMHat.NorthWest,
            HMHat.None
        };
        for (byte direction = 0; direction < dpadCases.Length; direction++)
        {
            Array.Clear(report);
            report[0] = 0x01;
            report[8] = direction;
            var mappedDpad = MapDualSenseReport(report, profile, defaultMapping);
            if (!mappedDpad.HasValue || mappedDpad.Value.Hat != dpadCases[direction])
                return Fail($"D-Pad-Mapping für Richtung {direction} ist falsch.");
        }

        for (byte invalidDirection = 9; invalidDirection < 16; invalidDirection++)
        {
            Array.Clear(report);
            report[0] = 0x01;
            report[8] = invalidDirection;
            var mappedDpad = MapDualSenseReport(report, profile, defaultMapping);
            if (!mappedDpad.HasValue || mappedDpad.Value.Hat != HMHat.None)
                return Fail($"Ungültiger D-Pad-Wert {invalidDirection} muss neutral bleiben.");
        }

        Array.Clear(report);
        report[0] = 0x01;
        report[1] = 0;
        report[2] = 255;
        report[3] = 128;
        report[4] = 128;
        report[5] = 255;
        report[6] = 0;
        report[8] = 0x08;
        var mapped = MapDualSenseReport(report, profile, defaultMapping);
        if (!mapped.HasValue) return Fail("Gültiger USB-Report wurde verworfen.");
        if (mapped.Value.Axes is null || mapped.Value.Axes.Count < 4)
            return Fail("Stick-/Trigger-Achsen fehlen.");
        if (profile.Sticks.Count < 2 || profile.Triggers.Count < 2)
            return Fail("Das Xbox-Profil deklariert nicht beide Sticks und Trigger.");
        var axes = mapped.Value.Axes;
        var leftStick = profile.Sticks[0];
        var rightStick = profile.Sticks[1];
        var leftTrigger = profile.Triggers[0];
        var rightTrigger = profile.Triggers[1];
        var mappedWithProfile = MapDualSenseReport(report, profile, mapping);
        if (!mappedWithProfile.HasValue || mappedWithProfile.Value.Axes is null ||
            !mappedWithProfile.Value.Axes.TryGetValue(leftStick.XAxis, out var profileLeftX) ||
            !mappedWithProfile.Value.Axes.TryGetValue(leftStick.YAxis, out var profileLeftY) ||
            !mappedWithProfile.Value.Axes.TryGetValue(rightStick.XAxis, out var profileRightX) ||
            !mappedWithProfile.Value.Axes.TryGetValue(rightStick.YAxis, out var profileRightY) ||
            Math.Abs(profileLeftX - NormalizeStick(report[1], 0.20f, true)) > 0.001f ||
            Math.Abs(profileLeftY - NormalizeStick(report[2], 0.20f, true)) > 0.001f ||
            Math.Abs(profileRightX - NormalizeStick(report[3], 0.30f, true)) > 0.001f ||
            Math.Abs(profileRightY - NormalizeStick(report[4], 0.30f, true)) > 0.001f)
            return Fail("Aktive Profil-Deadzones und Achseninvertierungen werden nicht auf alle vier Stickachsen angewendet.");
        if (!axes.TryGetValue(leftStick.XAxis, out var lx) ||
            !axes.TryGetValue(leftStick.YAxis, out var ly) ||
            !axes.TryGetValue(rightStick.XAxis, out var rx) ||
            !axes.TryGetValue(rightStick.YAxis, out var ry) ||
            !axes.TryGetValue(leftTrigger.Axis, out var lt) ||
            !axes.TryGetValue(rightTrigger.Axis, out var rt))
            return Fail("Mindestens eine der sechs analogen Achsen fehlt im gemappten Report.");
        if (Math.Abs(lx - NormalizeStick(0, 0.08f, false)) > 0.001f ||
            Math.Abs(ly - NormalizeStick(255, 0.08f, false)) > 0.001f ||
            Math.Abs(rx - NormalizeStick(128, 0.08f, false)) > 0.01f ||
            Math.Abs(ry - NormalizeStick(128, 0.08f, false)) > 0.01f ||
            Math.Abs(lt - 1.0f) > 0.001f || Math.Abs(rt) > 0.001f)
            return Fail("Stick- oder Trigger-Achsen werden nicht korrekt normalisiert.");
        if (mapped.Value.Buttons != HMButton.None || mapped.Value.Hat != HMHat.None)
            return Fail("Neutraler Report erzeugt unerwartete Eingaben.");
        // A physical stick pushed up must move toward the same end of the
        // virtual Y axis, not down. Check both vertical axes and their centers.
        if (!(NormalizeStick(0, 0.08f, false) < NormalizeStick(255, 0.08f, false)))
            return Fail("Y-Achsen sind invertiert: oben/unten ist vertauscht.");
        if (Math.Abs(NormalizeStick(128, 0.08f, false) - 0.5f) > 0.01f)
            return Fail("Stick-Mittelstellung liegt nicht in der Achsenmitte.");
        if (MapDualSenseReport(new byte[ReportLength], profile, defaultMapping).HasValue)
            return Fail("Report-ID 0 wurde fälschlich akzeptiert.");
        if (MapDualSenseReport(report[..20], profile, defaultMapping).HasValue)
            return Fail("Ein zu kurzer Report wurde fälschlich akzeptiert.");
        var neutralSubmissionAttempted = false;
        if (!TryNeutralizeOutput(() => neutralSubmissionAttempted = true) || !neutralSubmissionAttempted)
            return Fail("Helper shutdown did not attempt local neutral output submission.");

        Console.WriteLine("Controller Hub XInput helper self-tests passed.");
        return 0;
    }

    private static int Fail(string message)
    {
        Console.Error.WriteLine("SELF-TEST FAILED: " + message);
        return 1;
    }
}
