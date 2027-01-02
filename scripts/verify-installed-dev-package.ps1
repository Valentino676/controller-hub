param(
    [Parameter(Mandatory = $true)]
    [string]$InstallerPath
)
$ErrorActionPreference = 'Stop'
$installer = (Resolve-Path -LiteralPath $InstallerPath).Path
$programFiles = [Environment]::GetFolderPath('ProgramFiles')
$installRoot = Join-Path $programFiles 'Controller Hub Dev'
$app = Join-Path $installRoot 'Controller Hub.exe'
$sourceHelper = Join-Path $PSScriptRoot '..\src-tauri\resources\controller-hub-xinput-helper.exe'

Write-Output "INSTALLER=$installer"
$installerHash = (Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash
Write-Output "INSTALLER_SHA256=$installerHash"

$install = Start-Process -FilePath $installer -ArgumentList '/S' -Wait -PassThru
if ($install.ExitCode -ne 0) {
    throw "NSIS installer failed with exit code $($install.ExitCode)."
}
if (-not (Test-Path -LiteralPath $app -PathType Leaf)) {
    throw "Installed application executable is missing: $app"
}
if (-not (Test-Path -LiteralPath $sourceHelper -PathType Leaf)) {
    throw "Build input helper is missing: $sourceHelper"
}

$resourceCandidates = @(
    (Join-Path $installRoot 'resources\controller-hub-xinput-helper.exe'),
    (Join-Path $installRoot 'controller-hub-xinput-helper.exe')
)
$installedHelper = $resourceCandidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
if (-not $installedHelper) {
    throw 'The installed package does not contain the XInput helper in either supported resource layout.'
}
$sourceHash = (Get-FileHash -LiteralPath $sourceHelper -Algorithm SHA256).Hash
$installedHash = (Get-FileHash -LiteralPath $installedHelper -Algorithm SHA256).Hash
if ($sourceHash -ne $installedHash) {
    throw "Installed helper hash differs from build input. source=$sourceHash installed=$installedHash"
}
Write-Output "INSTALLED_APP=$app"
Write-Output "INSTALLED_HELPER=$installedHelper"
Write-Output "HELPER_SHA256=$installedHash"

$trustedWriterSids = @(
    'S-1-5-32-544', # BUILTIN\Administrators
    'S-1-5-18',     # NT AUTHORITY\SYSTEM
    'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464' # TrustedInstaller
)
$writeMask = [int64](
    [System.Security.AccessControl.FileSystemRights]::WriteData -bor
    [System.Security.AccessControl.FileSystemRights]::AppendData -bor
    [System.Security.AccessControl.FileSystemRights]::WriteAttributes -bor
    [System.Security.AccessControl.FileSystemRights]::WriteExtendedAttributes -bor
    [System.Security.AccessControl.FileSystemRights]::CreateFiles -bor
    [System.Security.AccessControl.FileSystemRights]::CreateDirectories -bor
    [System.Security.AccessControl.FileSystemRights]::ChangePermissions -bor
    [System.Security.AccessControl.FileSystemRights]::TakeOwnership -bor
    [System.Security.AccessControl.FileSystemRights]::Delete -bor
    [System.Security.AccessControl.FileSystemRights]::DeleteSubdirectoriesAndFiles
)
$pathsToVerify = @($programFiles, $installRoot, $app, $installedHelper)
$resourceDirectory = Join-Path $installRoot 'resources'
if (Test-Path -LiteralPath $resourceDirectory -PathType Container) {
    $pathsToVerify += $resourceDirectory
}
foreach ($path in $pathsToVerify | Select-Object -Unique) {
    $item = Get-Item -LiteralPath $path -Force
    if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw "Installed path unexpectedly resolves to a junction or symbolic link: $path"
    }
    $acl = Get-Acl -LiteralPath $path
    $owner = $acl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value
    if ($owner -notin $trustedWriterSids) {
        throw "Installed path has an untrusted owner ($owner): $path"
    }
    $writers = $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier]) |
        Where-Object {
            $_.AccessControlType -eq [System.Security.AccessControl.AccessControlType]::Allow -and
            $_.IdentityReference.Value -notin $trustedWriterSids -and
            (([int64]$_.FileSystemRights -band $writeMask) -ne 0)
        }
    if ($writers) {
        $identities = ($writers | ForEach-Object { $_.IdentityReference.Value } | Sort-Object -Unique) -join ', '
        throw "Untrusted principal has a write-capable ACE ($identities) on installed path: $path"
    }
}
Write-Output 'INSTALLED_ACL_CHECK_PASS'

$process = Start-Process -FilePath $app -PassThru
$startupDeadline = [DateTime]::UtcNow.AddSeconds(30)
$windowReady = $false
do {
    Start-Sleep -Milliseconds 500
    $process.Refresh()
    if ($process.HasExited) {
        throw "Installed Controller Hub exited during startup with code $($process.ExitCode)."
    }
    if ($process.MainWindowHandle -ne [IntPtr]::Zero -and
        $process.MainWindowTitle -eq 'Controller Hub') {
        $windowReady = $true
        break
    }
} while ([DateTime]::UtcNow -lt $startupDeadline)
if (-not $windowReady) {
    throw "Installed Controller Hub process remained alive but did not expose its expected main window. PID=$($process.Id); title='$($process.MainWindowTitle)'; handle=$($process.MainWindowHandle)"
}
Write-Output "INSTALLED_APP_START_PASS PID=$($process.Id) TITLE=$($process.MainWindowTitle)"
if (-not $process.CloseMainWindow()) {
    Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue
} elseif (-not $process.WaitForExit(10000)) {
    Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue
}
Write-Output 'INSTALLED_PACKAGE_SMOKE_PASS'
