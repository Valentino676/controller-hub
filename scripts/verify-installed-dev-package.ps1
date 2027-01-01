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

$adminsSid = 'S-1-5-32-544'
$untrustedSids = @('S-1-5-32-545', 'S-1-5-11', 'S-1-1-0')
$writeMask = [int64](
    [System.Security.AccessControl.FileSystemRights]::WriteData -bor
    [System.Security.AccessControl.FileSystemRights]::AppendData -bor
    [System.Security.AccessControl.FileSystemRights]::WriteAttributes -bor
    [System.Security.AccessControl.FileSystemRights]::WriteExtendedAttributes -bor
    [System.Security.AccessControl.FileSystemRights]::ChangePermissions -bor
    [System.Security.AccessControl.FileSystemRights]::TakeOwnership -bor
    [System.Security.AccessControl.FileSystemRights]::Delete -bor
    [System.Security.AccessControl.FileSystemRights]::DeleteSubdirectoriesAndFiles
)
foreach ($path in @($installRoot, $app, $installedHelper)) {
    $acl = Get-Acl -LiteralPath $path
    $owner = $acl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value
    if ($owner -notin @($adminsSid, 'S-1-5-18')) {
        throw "Installed path has an untrusted owner ($owner): $path"
    }
    $writers = $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier]) |
        Where-Object {
            $_.AccessControlType -eq [System.Security.AccessControl.AccessControlType]::Allow -and
            $_.IdentityReference.Value -in $untrustedSids -and
            (([int64]$_.FileSystemRights -band $writeMask) -ne 0)
        }
    if ($writers) { throw "Untrusted principal has a write-capable ACE on installed path: $path" }
}
Write-Output 'INSTALLED_ACL_CHECK_PASS'

$process = Start-Process -FilePath $app -PassThru
Start-Sleep -Seconds 12
$process.Refresh()
if ($process.HasExited) {
    throw "Installed Controller Hub exited during startup with code $($process.ExitCode)."
}
Write-Output "INSTALLED_APP_START_PASS PID=$($process.Id)"
if (-not $process.CloseMainWindow()) {
    Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue
} elseif (-not $process.WaitForExit(10000)) {
    Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue
}
Write-Output 'INSTALLED_PACKAGE_SMOKE_PASS'
