import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { spawnSync } from 'node:child_process';
import { test } from 'node:test';

const configScript = resolve('scripts/validate-updater-config.mjs');
const releaseScript = resolve('scripts/validate-release-version.mjs');
const publicKey = 'dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IERBNDU2OEU2REZFNDhEQjUKUldTMWplVGY1bWhGMmtiMnJBZENhamJrWm1qbzVDOXAyOWlvT1V1TnlIVXpWWnZOUzAvc2MrQTUK';

function writeJson(path, value) {
  writeFileSync(path, JSON.stringify(value, null, 2) + '\n');
}

function spawn(script, args, cwd, env = {}) {
  return spawnSync(process.execPath, [script, ...args], {
    cwd,
    encoding: 'utf8',
    env: { ...process.env, ...env },
  });
}

function createConfigFixture() {
  const directory = mkdtempSync(join(tmpdir(), 'controller-hub-config-test-'));
  mkdirSync(join(directory, 'src-tauri/windows'), { recursive: true });
  writeFileSync(join(directory, 'src-tauri/windows/installer-hooks.nsh'), '!macro NSIS_HOOK_PREINSTALL\n!macroend\n');
  const updater = { pubkey: publicKey, requireSignedVersion: true };
  const installer = { windows: { nsis: { installerHooks: './windows/installer-hooks.nsh' } } };
  writeJson(join(directory, 'src-tauri/tauri.conf.json'), {
    productName: 'Controller Hub', identifier: 'com.controllerhub.desktop',
    bundle: installer,
    plugins: { updater: { ...updater, endpoints: ['https://github.com/example/controller-hub/releases/latest/download/latest.json'] } },
  });
  writeJson(join(directory, 'src-tauri/tauri.dev.conf.json'), {
    productName: 'Controller Hub Dev', identifier: 'com.controllerhub.desktop.dev',
    bundle: installer,
    plugins: { updater: { ...updater, endpoints: ['https://github.com/example/controller-hub/releases/download/dev/latest.json'] } },
  });
  writeJson(join(directory, 'src-tauri/tauri.dev-validation.conf.json'), {
    productName: 'Controller Hub Dev', identifier: 'com.controllerhub.desktop.dev',
    bundle: { ...installer, createUpdaterArtifacts: false },
    plugins: { updater: { ...updater, endpoints: ['https://github.com/example/controller-hub/releases/download/dev/latest.json'] } },
  });
  writeJson(join(directory, 'src-tauri/tauri.fivem-test.conf.json'), {
    productName: 'Controller Hub Dev', identifier: 'com.controllerhub.desktop.dev',
    bundle: installer,
    plugins: { updater: { ...updater, endpoints: ['https://github.com/example/controller-hub/releases/download/dev/latest.json'] } },
  });
  writeJson(join(directory, 'src-tauri/tauri.release.conf.json'), {
    bundle: installer,
    plugins: { updater: { ...updater } },
  });
  return directory;
}

test('accepts consistent signed-version config for dev and stable channels', () => {
  const directory = createConfigFixture();
  try {
    for (const channel of ['dev', 'release']) {
      const result = spawn(configScript, [channel], directory);
      assert.equal(result.status, 0, result.stderr);
    }
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test('rejects different public keys across Tauri configs', () => {
  const directory = createConfigFixture();
  try {
    const path = join(directory, 'src-tauri/tauri.release.conf.json');
    const config = JSON.parse(readFileSync(path, 'utf8'));
    config.plugins.updater.pubkey = publicKey.slice(0, -4) + 'AAAA';
    writeJson(path, config);
    const result = spawn(configScript, ['release'], directory);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /same non-empty updater public key/);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

function createReleaseFixture() {
  const directory = mkdtempSync(join(tmpdir(), 'controller-hub-release-test-'));
  mkdirSync(join(directory, 'src-tauri'));
  const version = '1.0.0';
  writeJson(join(directory, 'package.json'), { name: 'controller-hub', version });
  writeJson(join(directory, 'package-lock.json'), {
    name: 'controller-hub',
    version,
    lockfileVersion: 3,
    packages: { '': { name: 'controller-hub', version } },
  });
  writeJson(join(directory, 'src-tauri/tauri.conf.json'), { version });
  writeFileSync(join(directory, 'src-tauri/Cargo.toml'), '[package]\nname = "controller-hub"\nversion = "' + version + '"\nedition = "2021"\n');
  writeFileSync(join(directory, 'src-tauri/Cargo.lock'), '[[package]]\nname = "controller-hub"\nversion = "' + version + '"\n');
  return directory;
}

test('rejects pre-1.0 versions from the public release channel', () => {
  const directory = createReleaseFixture();
  try {
    const packagePath = join(directory, 'package.json');
    const packageLockPath = join(directory, 'package-lock.json');
    const tauriPath = join(directory, 'src-tauri/tauri.conf.json');
    const cargoTomlPath = join(directory, 'src-tauri/Cargo.toml');
    const cargoLockPath = join(directory, 'src-tauri/Cargo.lock');
    const packageJson = JSON.parse(readFileSync(packagePath, 'utf8'));
    const packageLock = JSON.parse(readFileSync(packageLockPath, 'utf8'));
    packageJson.version = '0.9.9';
    packageLock.version = '0.9.9';
    packageLock.packages[''].version = '0.9.9';
    writeJson(packagePath, packageJson);
    writeJson(packageLockPath, packageLock);
    writeJson(tauriPath, { version: '0.9.9' });
    writeFileSync(cargoTomlPath, '[package]\nname = "controller-hub"\nversion = "0.9.9"\nedition = "2021"\n');
    writeFileSync(cargoLockPath, '[[package]]\nname = "controller-hub"\nversion = "0.9.9"\n');
    const result = spawn(releaseScript, [], directory, { RELEASE_TAG: 'v0.9.9' });
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /0\.x versions are reserved for development builds/);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test('accepts stable tag only when every manifest and lockfile agrees', () => {
  const directory = createReleaseFixture();
  try {
    const success = spawn(releaseScript, [], directory, { RELEASE_TAG: 'v1.0.0' });
    assert.equal(success.status, 0, success.stderr);

    const mismatchPath = join(directory, 'src-tauri/Cargo.lock');
    writeFileSync(mismatchPath, '[[package]]\nname = "controller-hub"\nversion = "0.9.9"\n');
    const mismatch = spawn(releaseScript, [], directory, { RELEASE_TAG: 'v1.0.0' });
    assert.notEqual(mismatch.status, 0);
    assert.match(mismatch.stderr, /does not match all manifests and lockfiles/);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test('development update path filter covers all Tauri, frontend, helper and generator inputs', () => {
  const workflow = readFileSync(resolve('.github/workflows/dev-update.yml'), 'utf8');
  for (const required of [
    '"src/**"',
    '"src-tauri/**"',
    '"package.json"',
    '"package-lock.json"',
    '"scripts/**"',
    '"tools/**"',
    '".github/actions/**"',
    '".github/workflows/**"',
  ]) {
    assert.ok(workflow.includes(required), 'missing dev-update path filter: ' + required);
  }
});

test('elevated helper is staged and recovery data is protected outside AppData', () => {
  const helper = readFileSync(resolve('tools/controller-hub-xinput-helper/HidHideMask.cs'), 'utf8');
  const virtualOutput = readFileSync(resolve('src-tauri/src/controller/virtual_output.rs'), 'utf8');
  const lib = readFileSync(resolve('src-tauri/src/lib.rs'), 'utf8');
  assert.match(virtualOutput, /SHGetKnownFolderPath/);
  assert.match(virtualOutput, /FOLDERID_PROGRAM_DATA/);
  assert.match(virtualOutput, /run_elevated_helper_command/);
  assert.match(virtualOutput, /SetAccessRuleProtection/);
  assert.match(virtualOutput, /Get-FileHash/);
  assert.match(virtualOutput, /Assert-NotReparseFile/);
  assert.match(virtualOutput, /Protect-File/);
  assert.doesNotMatch(virtualOutput, /driver-installer/);
  assert.match(helper, /ExpectedRecoveryStatePath/);
  assert.match(helper, /ProtectRecoveryFile/);
  assert.match(helper, /EnsureRecoveryDirectoryIsProtected/);
  assert.match(helper, /EnsureRecoveryFileIsProtected/);
  assert.match(helper, /EnsureHelperRuntimeIsProtected/);
  assert.match(helper, /BuiltinAdministratorsSid/);
  assert.match(helper, /FileSystemRights\.Read/);
  assert.match(virtualOutput, /FileSystemRights\]::ReadAndExecute/);
  assert.match(lib, /hidhide_state_path\(\)/);
  assert.match(lib, /hidhide_status_path\(\)/);
});

test('elevated helper never writes startup diagnostics to a user-controlled path', () => {
  const helper = readFileSync(resolve('tools/controller-hub-xinput-helper/Program.cs'), 'utf8');
  const virtualOutput = readFileSync(resolve('src-tauri/src/controller/virtual_output.rs'), 'utf8');
  assert.match(helper, /args\.Length != 6/);
  assert.doesNotMatch(helper, /--startup-log|File\.AppendAllText/);
  assert.doesNotMatch(virtualOutput, /startup_log|escaped_startup_log|--startup-log/);
});

test('FiveM telemetry is excluded from stable XInput builds', () => {
  const cargo = readFileSync(resolve('src-tauri/Cargo.toml'), 'utf8');
  const lib = readFileSync(resolve('src-tauri/src/lib.rs'), 'utf8');
  const gameModules = readFileSync(resolve('src-tauri/src/games/mod.rs'), 'utf8');
  const devWorkflow = readFileSync(resolve('.github/workflows/dev-update.yml'), 'utf8');
  const releaseWorkflow = readFileSync(resolve('.github/workflows/release.yml'), 'utf8');
  assert.match(cargo, /^fivem-telemetry\s*=\s*\[\]$/m);
  assert.doesNotMatch(cargo, /^fivem-xinput\s*=/m);
  assert.match(lib, /#\[cfg\(feature = "fivem-telemetry"\)\]\s*mod fivem_bridge/);
  assert.match(gameModules, /#\[cfg\(feature = "fivem-telemetry"\)\]\s*pub mod telemetry_runtime/);
  assert.match(gameModules, /#\[cfg\(feature = "fivem-telemetry"\)\]\s*pub mod vehicle_reference/);
  assert.match(lib, /#\[cfg\(feature = "fivem-telemetry"\)\]\s*let telemetry_runtime/);
  assert.match(lib, /#\[cfg\(feature = "fivem-telemetry"\)\]\s*let builder = builder\.manage\(telemetry_runtime/);
  assert.match(devWorkflow, /--features fivem-telemetry/);
  assert.match(devWorkflow, /--features "xinput-compatibility fivem-telemetry"/);
  assert.match(devWorkflow, /--features xinput-compatibility/);
  assert.match(devWorkflow, /publish:\r?\n\s+description:[^\r\n]+\r?\n\s+required: true\r?\n\s+type: boolean\r?\n\s+default: false/);
  assert.match(devWorkflow, /inputs\.publish == true/);
  assert.match(releaseWorkflow, /--features xinput-compatibility/);
  assert.doesNotMatch(releaseWorkflow, /--features fivem-xinput/);
});

test('XInput UI is only enabled when the matching backend feature is compiled', () => {
  const app = readFileSync(resolve('src/App.tsx'), 'utf8');
  const build = readFileSync(resolve('.github/workflows/build-windows.yml'), 'utf8');
  const release = readFileSync(resolve('.github/workflows/release.yml'), 'utf8');
  const dev = readFileSync(resolve('.github/workflows/dev-update.yml'), 'utf8');
  assert.match(app, /const XINPUT_ENABLED = import\.meta\.env\.VITE_XINPUT_ENABLED === "true"/);
  assert.match(app, /const universalMode = XINPUT_ENABLED && universalXInputEnabledRef\.current/);
  assert.match(app, /\{XINPUT_ENABLED && <section className="tester-card tester-output-card">/);
  assert.match(build, /VITE_XINPUT_ENABLED: "true"/);
  assert.match(release, /VITE_XINPUT_ENABLED: "true"/);
  assert.match(dev, /VITE_XINPUT_ENABLED: "true"/);
});

test('FiveM telemetry follows the full GTA process identity across PID reuse', () => {
  const app = readFileSync(resolve('src/App.tsx'), 'utf8');
  const lib = readFileSync(resolve('src-tauri/src/lib.rs'), 'utf8');
  const adapter = readFileSync(resolve('src-tauri/src/games/fivem_adapter.rs'), 'utf8');
  assert.match(app, /invoke<string \| null>\("get_fivem_process_id"\)/);
  assert.match(app, /fiveMTelemetryProcessIdentity !== fiveMProcessId/);
  assert.match(app, /fiveMProcessId === null && fiveMTelemetryProcessIdentity !== null/);
  assert.doesNotMatch(app, /fiveMTelemetryStarted/);
  assert.match(lib, /async fn get_fivem_process_id\(\) -> Result<Option<String>, String>/);
  assert.match(lib, /runtime\.start\(pid, process_started_at_100ns, audio_capture_allowed\)/);
  assert.match(adapter, /find_fivem_process_identity/);
});

test('Windows validation runs tests for universal XInput and FiveM feature sets', () => {
  const workflow = readFileSync(resolve('.github/workflows/build-windows.yml'), 'utf8');
  assert.match(workflow, /cargo test --locked --manifest-path src-tauri\/Cargo\.toml --no-default-features/);
  assert.match(workflow, /cargo test --locked --manifest-path src-tauri\/Cargo\.toml --features xinput-compatibility/);
  assert.match(workflow, /cargo test --locked --manifest-path src-tauri\/Cargo\.toml --features fivem-telemetry/);
  assert.match(workflow, /cargo test --locked --manifest-path src-tauri\/Cargo\.toml --features "xinput-compatibility fivem-telemetry"/);
});

test('elevated operations require a protected per-machine installation', () => {
  const config = readFileSync(resolve('src-tauri/tauri.conf.json'), 'utf8');
  const virtualOutput = readFileSync(resolve('src-tauri/src/controller/virtual_output.rs'), 'utf8');
  const helper = readFileSync(resolve('tools/controller-hub-xinput-helper/HidHideMask.cs'), 'utf8');
  const program = readFileSync(resolve('tools/controller-hub-xinput-helper/Program.cs'), 'utf8');
  const main = readFileSync(resolve('src-tauri/src/main.rs'), 'utf8');
  const helperBuildAction = readFileSync(resolve('.github/actions/build-xinput-helper/action.yml'), 'utf8');
  assert.match(main, /if cfg!\(debug_assertions\)\s*\{\s*return Ok\(false\);\s*\}/,
    'debug/source launches must remain usable without a Program Files installation');
  assert.match(helperBuildAction, /Get-FileHash -Path \$helper[\s\S]*?Get-FileHash -Path \$stagedHelper/);
  assert.match(helperBuildAction, /& \$stagedHelper --self-test[\s\S]*?Published self-contained Controller Hub XInput helper self-tests failed/);
  assert.match(config, /"installMode":\s*"perMachine"/);
  assert.match(virtualOutput, /ensure_per_machine_install/);
  assert.match(virtualOutput, /data1: 0x6D809377/);
  assert.match(virtualOutput, /data1: 0x7C5A40EF/);
  assert.doesNotMatch(virtualOutput, /data1: 0xA77F5D77/);
  assert.match(helper, /EnsureControllerHubAppPathIsProtected/);
  assert.match(helper, /ProgramFilesX86/);
  assert.doesNotMatch(helper, /GetEnvironmentVariable\("Program(?:W6432|Files)/);
  assert.match(helper, /IsTrustedInstallOwner/);
  assert.match(helper, /SelfTestInstallOwnerValidationRejectsUntrustedOwners/);
  assert.match(helper, /AccessControlSections\.Access \| AccessControlSections\.Owner/);
  assert.match(helper, /DeleteSubdirectoriesAndFiles/);
  assert.match(helper, /Installationsverzeichnisse dürfen keine Junctions/);
  assert.equal((program.match(/EnsureControllerHubAppPathIsProtected\(appPath\)/g) || []).length, 4,
    'driver install, driver uninstall, HidHide install, and recovery must all validate the app path');
  assert.match(virtualOutput, /"--uninstall-driver"/);
  assert.match(program, /args\.Length == 3 && args\[0\] == "--uninstall-driver"/);
  assert.match(program, /args\.Length == 2 && args\[0\] == "--install-driver"/);
  assert.match(program, /args\.Length == 3 && args\[0\] == "--restore-hidhide"/);
  assert.match(program, /var resourceRoot = Path\.Combine\(appDirectory, "resources"\)/);
  assert.match(program, /fullUninstallerPath\.StartsWith\(resourceRoot, StringComparison\.OrdinalIgnoreCase\)/);
  assert.match(program, /HidHideMask\.EnsureProtectedProgramFilesExecutable\(fullUninstallerPath\)/);
  assert.match(program, /HidHideMask\.EnsureProtectedProgramFilesExecutable\(installerPath\)/);
  assert.doesNotMatch(program, /EnsureControllerHubAppPathIsProtected\((?:installerPath|fullUninstallerPath)\)/,
    'bundled installer and uninstaller must use the protected resource-path policy, not the exact app identity policy');
  const hidhideSetup = readFileSync(resolve('tools/controller-hub-xinput-helper/HidHideSetup.cs'), 'utf8');
  const verifyStart = hidhideSetup.indexOf('public static void VerifyInstaller(string installerPath)');
  const verifyEnd = hidhideSetup.indexOf('private static void VerifyInstaller(Stream stream)', verifyStart);
  assert.ok(verifyStart >= 0 && verifyEnd > verifyStart, 'hash-only installer verification method must exist');
  const hashOnlyVerifier = hidhideSetup.slice(verifyStart, verifyEnd);
  assert.ok(hashOnlyVerifier.includes('new FileStream(') && hashOnlyVerifier.includes('FileShare.Read'),
    'hash-only CI verification must read the staged artifact without requiring Program Files');
  assert.ok(!hashOnlyVerifier.includes('OpenProtectedProgramFilesExecutable'),
    'hash-only CI verification does not execute the installer');
  assert.ok(hidhideSetup.includes('using var installerGuard = HidHideMask.OpenProtectedProgramFilesExecutable(installerPath)'),
    'the privileged installer launch must still pin a protected Program Files file handle');
  assert.match(hidhideSetup, /private static void Run\(string executable[\s\S]*?OpenProtectedProgramFilesExecutable\(executable\)/);
  assert.match(helper, /OpenProtectedProgramFilesExecutable/);
  assert.match(helper, /private static string Run\(string cli, params string\[\] arguments\)[\s\S]*?OpenProtectedProgramFilesExecutable\(cli\)[\s\S]*?WorkingDirectory = cliDirectory/,
    'every elevated HidHide CLI operation must pin the trusted executable and use its protected directory');
  assert.match(helper, /new ProcessStartInfo\(pnputil\)[\s\S]*?WorkingDirectory = Path\.GetDirectoryName\(pnputil\)!/,
    'the elevated Windows device utility must use its trusted System32 working directory');
  assert.match(helper, /FILE_SHARE_READ|0x00000001/);
  assert.match(helper, /FILE_FLAG_OPEN_REPARSE_POINT|0x00200000/);
  assert.match(helper, /GetFinalPathNameByHandleW/);
  assert.match(helper, /SelfTestUnprivilegedTokenCannotSwapProtectedInstallDirectory/,
    'the Windows helper must test parent-directory replacement under a restricted standard-user token');
  assert.match(helper, /CreateRestrictedToken/);
  assert.match(helper, /WindowsIdentity\.RunImpersonated/);
  assert.match(program, /SelfTestUnprivilegedTokenCannotSwapProtectedInstallDirectory/);
  assert.match(virtualOutput, /FileShare\]::Read/);
  assert.match(virtualOutput, /stagedGuard\.Dispose\(\)/);
  assert.equal((virtualOutput.match(/function Open-TrustedSourcePath\(\[string\]\$path, \[string\]\$appPath\)/g) || []).length, 2,
    'both elevated helper staging paths must define the same trusted-source validation');
  assert.equal((virtualOutput.match(/\$sourceGuard = Open-TrustedSourcePath \$source \$app/g) || []).length, 2,
    'both elevated helper staging paths must validate and pin the source before staging');
  assert.match(virtualOutput, /\$app = __APP__/,
    'the second elevated command path must pass the installed executable path into source validation');
  assert.match(virtualOutput, /\.replace\("__APP__", &escaped_app\)/,
    'the installed executable path must be safely quoted into the elevated source guard');
  assert.equal((virtualOutput.match(/\$sourceGuard\.CopyTo\(\$stagedWriter\)/g) || []).length, 2,
    'both elevated helper staging paths must copy from the pinned source handle');
  assert.equal((virtualOutput.match(/finally\s*\{\s*\$stagedGuard\.Dispose\(\)\s*\$sourceGuard\.Dispose\(\)\s*\}/g) || []).length, 2,
    'both elevated helper staging paths must release the source handle after process creation');
  assert.match(virtualOutput, /GetFolderPath\(\[Environment\+SpecialFolder\]::ProgramFiles\)/,
    'source trust must use the Windows Known Folder API, not caller-controlled ProgramFiles environment variables');
  assert.match(virtualOutput, /GetFolderPath\(\[Environment\+SpecialFolder\]::ProgramFilesX86\)/);
  assert.match(virtualOutput, /GetOwner\(\[System\.Security\.Principal\.SecurityIdentifier\]\)/,
    'source trust must validate owner SIDs on the executable and its parent chain');
  assert.match(virtualOutput, /FileShare\]::Read/,
    'source handles must deny write and delete sharing while staging');
  assert.equal((virtualOutput.match(/GetFinalPathNameByHandleW/g) || []).length, 2,
    'both source guards must verify the final path resolved from the opened file handle');
  assert.match(virtualOutput, /\$diagnosticReady = \$false[\s\S]*?if \(\$diagnosticReady\)/,
    'the elevated staging trap must not write diagnostics before the ProgramData runtime directory is protected');
  assert.match(virtualOutput, /let diagnostic = helper_runtime_dir\.join/,
    'staging diagnostics must live inside the protected HelperRuntime directory');
  const initialStageStart = virtualOutput.indexOf("let elevated_script = r#");
  const initialStageEnd = virtualOutput.indexOf('"#;', initialStageStart);
  assert.ok(initialStageStart >= 0 && initialStageEnd > initialStageStart,
    'initial elevated helper staging script must be present');
  const initialStageScript = virtualOutput.slice(initialStageStart, initialStageEnd);
  assert.match(initialStageScript, /\$stagedGuard = \[System\.IO\.File\]::Open\([\s\S]*?\[System\.IO\.FileShare\]::Read\)/,
    'initial elevated helper staging must deny write/delete sharing on the staged image');
  assert.match(initialStageScript, /\$stagedGuard\.Dispose\(\)/,
    'initial elevated helper staging must release its pinned handle after process creation');
  assert.match(initialStageScript, /\$stagedGuard = [\s\S]*?Get-FileHash[\s\S]*?Start-Process[\s\S]*?finally \{[\s\S]*?\$stagedGuard\.Dispose\(\)/,
    'staged image handle must cover final hash verification and process creation');
  assert.match(virtualOutput, /verifiedAcl\.AreAccessRulesProtected/);
  assert.equal((virtualOutput.match(/function Assert-NoUntrustedDirectoryWriters/g) || []).length, 2,
    'both elevated ProgramData scripts must define the directory write-ACE guard');
  assert.equal((virtualOutput.match(/function Assert-TrustedDirectoryParent/g) || []).length, 2,
    'both elevated ProgramData scripts must validate the parent directory');
  assert.equal((virtualOutput.match(/\$trustedCreatorOwner = \$sid -eq 'S-1-3-0'/g) || []).length, 2,
    'both ProgramData scripts must narrowly allow only inherit-only CREATOR OWNER ACEs');
  assert.equal((virtualOutput.match(/-not \$trustedCreatorOwner/g) || []).length, 2,
    'CREATOR OWNER must not bypass write checks unless its ACE is inherit-only');
  const directoryProtectors = [...virtualOutput.matchAll(/function Protect-Directory\(\[string\]\$path\) \{[\s\S]*?\n\}/g)]
    .map(match => match[0]);
  assert.equal(directoryProtectors.length, 2,
    'initial helper staging and recovery command must both protect their directories');
  for (const protector of directoryProtectors) {
    const firstWriteGuard = protector.indexOf('Assert-NoUntrustedDirectoryWriters $path');
    const applyAcl = protector.indexOf('Set-Acl -LiteralPath $path -AclObject $acl');
    assert.ok(firstWriteGuard >= 0 && applyAcl > firstWriteGuard,
      'existing or newly created directories must reject untrusted write ACEs before ACL normalization');
    assert.match(protector, /createdOwner/,
      'newly created directories must have their owner validated before use');
    assert.match(protector, /Assert-NoUntrustedDirectoryWriters \$path[\s\S]*?Set-Acl[\s\S]*?Assert-NoUntrustedDirectoryWriters \$path/,
      'directory ACL must be checked before and after it is applied');
  }
  assert.equal((virtualOutput.match(/Assert-TrustedDirectoryParent \$root/g) || []).length, 2,
    'both elevated ProgramData paths must validate the parent before creating or protecting the ControllerHub root');
  assert.equal((virtualOutput.match(/function Assert-NoUntrustedDirectoryWriters\(\[string\]\$path, \[switch\]\$AllowCreateDirectories\)/g) || []).length, 2,
    'both production ACL guards must expose the narrowly scoped parent-directory creation exception');
  assert.equal((virtualOutput.match(/Assert-NoUntrustedDirectoryWriters \$parent -AllowCreateDirectories/g) || []).length, 2,
    'only the ProgramData parent check may allow ordinary child-directory creation');
  assert.equal((virtualOutput.match(/-bnot \[int\]\[System\.Security\.AccessControl\.FileSystemRights\]::CreateDirectories/g) || []).length, 2,
    'the parent exception must remove only CreateDirectories from the forbidden-rights mask');
  const directoryGuardStart = virtualOutput.indexOf('function Assert-NoUntrustedDirectoryWriters([string]$path, [switch]$AllowCreateDirectories) {');
  const parentGuardStart = virtualOutput.indexOf('function Assert-TrustedDirectoryParent([string]$path) {', directoryGuardStart);
  const protectDirectoryStart = virtualOutput.indexOf('function Protect-Directory([string]$path) {', parentGuardStart);
  assert.ok(directoryGuardStart >= 0 && parentGuardStart > directoryGuardStart &&
    protectDirectoryStart > parentGuardStart,
    'production ProgramData ACL guard function declarations must be present in order');
  const protectDirectoryEnd = virtualOutput.indexOf(
    '$root = Split-Path -Parent $runtime', protectDirectoryStart);
  assert.ok(protectDirectoryEnd > protectDirectoryStart,
    'initial staging Protect-Directory function must be present');
  // Include Protect-Directory itself: the integration fixture calls the
  // production function to test pre-creation and check-to-create races.
  const programDataAclGuards = virtualOutput.slice(directoryGuardStart, protectDirectoryEnd);
  const recoveryDirectoryGuardStart = virtualOutput.indexOf(
    'function Assert-NoUntrustedDirectoryWriters([string]$path, [switch]$AllowCreateDirectories) {',
    protectDirectoryStart);
  const recoveryParentGuardStart = virtualOutput.indexOf(
    'function Assert-TrustedDirectoryParent([string]$path) {', recoveryDirectoryGuardStart);
  const recoveryProtectDirectoryStart = virtualOutput.indexOf(
    'function Protect-Directory([string]$path) {', recoveryParentGuardStart);
  assert.ok(recoveryDirectoryGuardStart > protectDirectoryStart &&
    recoveryParentGuardStart > recoveryDirectoryGuardStart &&
    recoveryProtectDirectoryStart > recoveryParentGuardStart,
    'recovery ProgramData ACL guard function declarations must be present in order');
  const recoveryProtectDirectoryEnd = virtualOutput.indexOf(
    'function Assert-NotReparseFile([string]$path) {', recoveryProtectDirectoryStart);
  assert.ok(recoveryProtectDirectoryEnd > recoveryProtectDirectoryStart,
    'recovery Protect-Directory function must be present');
  const recoveryProgramDataAclGuards = virtualOutput.slice(
    recoveryDirectoryGuardStart, recoveryProtectDirectoryEnd);
  const aclIntegrationScript = String.raw`$ErrorActionPreference = 'Stop'
Import-Module Microsoft.PowerShell.Security -ErrorAction Stop
${programDataAclGuards}
$testDirectory = Join-Path $env:TEMP ('controller-hub-programdata-acl-' + [Guid]::NewGuid().ToString('N'))
[System.IO.Directory]::CreateDirectory($testDirectory) | Out-Null
try {
    $admins = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-32-544')
    $users = New-Object System.Security.Principal.SecurityIdentifier('S-1-5-32-545')
    $creatorOwner = New-Object System.Security.Principal.SecurityIdentifier('S-1-3-0')
    $acl = New-Object System.Security.AccessControl.DirectorySecurity
    $acl.SetAccessRuleProtection($true, $false)
    $acl.SetOwner($admins)
    $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new(
        $admins, [System.Security.AccessControl.FileSystemRights]::FullControl,
        [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new(
        $users, [System.Security.AccessControl.FileSystemRights]::WriteData,
        [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    Set-Acl -LiteralPath $testDirectory -AclObject $acl
    $rejected = $false
    try { Assert-NoUntrustedDirectoryWriters $testDirectory } catch { $rejected = $true }
    if (-not $rejected) { throw 'Untrusted Users write ACE was not rejected.' }

    # Creating a child directory in ProgramData is a normal Windows permission.
    # It is safe to permit on the parent only: a pre-created target is separately
    # rejected by the production owner/protected-ACL checks.
    $acl.RemoveAccessRuleAll([System.Security.AccessControl.FileSystemAccessRule]::new(
        $users, [System.Security.AccessControl.FileSystemRights]::FullControl,
        [System.Security.AccessControl.AccessControlType]::Allow))
    $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new(
        $users, [System.Security.AccessControl.FileSystemRights]::CreateDirectories,
        [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    Set-Acl -LiteralPath $testDirectory -AclObject $acl
    Assert-NoUntrustedDirectoryWriters $testDirectory -AllowCreateDirectories
    $rejected = $false
    try { Assert-NoUntrustedDirectoryWriters $testDirectory } catch { $rejected = $true }
    if (-not $rejected) { throw 'CreateDirectories was allowed without the explicit parent-only exception.' }

    # Build a fresh protected ACL rather than mutating the earlier adversarial
    # fixture. RemoveAccessRuleAll can leave rights that were merged by Windows
    # ACL canonicalization; a new descriptor makes this parent fixture exact.
    $parentAcl = New-Object System.Security.AccessControl.DirectorySecurity
    $parentAcl.SetAccessRuleProtection($true, $false)
    $parentAcl.SetOwner($admins)
    $parentAcl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new(
        $admins, [System.Security.AccessControl.FileSystemRights]::FullControl,
        [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    $parentAcl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new(
        $users, [System.Security.AccessControl.FileSystemRights]::ReadAndExecute,
        [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    $parentAcl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new(
        $users, [System.Security.AccessControl.FileSystemRights]::CreateDirectories,
        [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    $parentAcl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new(
        $creatorOwner, [System.Security.AccessControl.FileSystemRights]::FullControl,
        [System.Security.AccessControl.InheritanceFlags]::ContainerInherit -bor [System.Security.AccessControl.InheritanceFlags]::ObjectInherit,
        [System.Security.AccessControl.PropagationFlags]::InheritOnly,
        [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    Set-Acl -LiteralPath $testDirectory -AclObject $parentAcl
    Assert-NoUntrustedDirectoryWriters $testDirectory -AllowCreateDirectories
    Assert-TrustedDirectoryParent (Join-Path $testDirectory 'ControllerHub')

    # The ProgramData exception is path-bound. The same GENERIC_WRITE ACE
    # must remain rejected on any other parent, even with the parent switch.
    $genericWriteAcl = New-Object System.Security.AccessControl.DirectorySecurity
    $genericWriteAcl.SetAccessRuleProtection($true, $false)
    $genericWriteAcl.SetOwner($admins)
    $genericWriteAcl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new(
        $admins, [System.Security.AccessControl.FileSystemRights]::FullControl,
        [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    $genericWriteAcl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new(
        $users, [System.Security.AccessControl.FileSystemRights]::Write,
        [System.Security.AccessControl.InheritanceFlags]::ContainerInherit,
        [System.Security.AccessControl.PropagationFlags]::None,
        [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    Set-Acl -LiteralPath $testDirectory -AclObject $genericWriteAcl
    $genericWriteRejected = $false
    try { Assert-NoUntrustedDirectoryWriters $testDirectory -AllowCreateDirectories }
    catch { $genericWriteRejected = $true }
    if (-not $genericWriteRejected) {
        throw 'The ProgramData-only Users GENERIC_WRITE exception was accepted on an unrelated directory.'
    }

    # A pre-existing directory can have a trusted owner and protected DACL
    # while still granting Users write access. Reject it before replacing the
    # descriptor; normalizing it in place would leave a check-to-ACL race.
    $writableExisting = Join-Path $testDirectory 'WritableExistingControllerHub'
    [System.IO.Directory]::CreateDirectory($writableExisting) | Out-Null
    $writableAcl = New-Object System.Security.AccessControl.DirectorySecurity
    $writableAcl.SetAccessRuleProtection($true, $false)
    $writableAcl.SetOwner($admins)
    $writableAcl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new(
        $admins, [System.Security.AccessControl.FileSystemRights]::FullControl,
        [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    $writableAcl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new(
        $users, [System.Security.AccessControl.FileSystemRights]::WriteData,
        [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    Set-Acl -LiteralPath $writableExisting -AclObject $writableAcl
    $writableRejected = $false
    try { Protect-Directory $writableExisting } catch { $writableRejected = $true }
    if (-not $writableRejected) {
        throw 'A trusted-owner directory with an untrusted write ACE was normalized instead of rejected.'
    }
    $writableAfter = Get-Acl -LiteralPath $writableExisting
    $writableUsersWrite = $writableAfter.GetAccessRules(
        $true, $true, [System.Security.Principal.SecurityIdentifier]) |
        Where-Object { $_.IdentityReference.Value -eq $users.Value -and
            $_.AccessControlType -eq [System.Security.AccessControl.AccessControlType]::Allow -and
            (($_.FileSystemRights -band [System.Security.AccessControl.FileSystemRights]::WriteData) -ne 0) }
    if (-not $writableUsersWrite) {
        throw 'Protect-Directory changed the untrusted ACL before rejecting the directory.'
    }

    # Exercise the real ProgramData boundary using a separate local standard-user process.
    $testUser = 'ch_acl_' + [Guid]::NewGuid().ToString('N').Substring(0, 12)
    # net.exe prompts interactively for passwords longer than 14 characters on
    # compatibility paths. Keep this random password at 12 characters while
    # retaining upper/lowercase, digit, and special-character complexity.
    $passwordAlphabet = 'abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789'
    $passwordBytes = [Security.Cryptography.RandomNumberGenerator]::GetBytes(8)
    $passwordSuffix = -join ($passwordBytes | ForEach-Object { $passwordAlphabet[[int]$_ % $passwordAlphabet.Length] })
    $testPassword = 'aA1!' + $passwordSuffix
    $userCreated = $false
    $programDataTarget = Join-Path $env:ProgramData ('ControllerHub-acl-' + [Guid]::NewGuid().ToString('N'))
    $racePath = Join-Path $env:ProgramData ('ControllerHub-race-' + [Guid]::NewGuid().ToString('N'))
    try {
        $netOutput = & (Join-Path (Join-Path $env:SystemRoot 'System32') 'net.exe') user $testUser $testPassword /add 2>&1
        $netExitCode = $LASTEXITCODE
        if ($netExitCode -ne 0) { throw "Could not create the temporary standard-user account (exit $netExitCode): $($netOutput -join ' ')" }
        $userCreated = $true
        $credential = [System.Management.Automation.PSCredential]::new("$env:COMPUTERNAME\$testUser", (ConvertTo-SecureString $testPassword -AsPlainText -Force))
        # Launch real PowerShell child processes with a primary token for the
        # temporary local standard account. This is intentionally not thread
        # impersonation: ACL decisions are made by a separate Windows process.
        Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

public static class ControllerHubAclFixtureIdentity
{
    private const int LOGON32_LOGON_INTERACTIVE = 2;
    private const int LOGON32_PROVIDER_DEFAULT = 0;
    private const uint WAIT_OBJECT_0 = 0x00000000;
    private const uint WAIT_TIMEOUT = 0x00000102;

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct STARTUPINFO
    {
        public uint cb;
        public IntPtr lpReserved;
        public IntPtr lpDesktop;
        public IntPtr lpTitle;
        public uint dwX;
        public uint dwY;
        public uint dwXSize;
        public uint dwYSize;
        public uint dwXCountChars;
        public uint dwYCountChars;
        public uint dwFillAttribute;
        public uint dwFlags;
        public ushort wShowWindow;
        public ushort cbReserved2;
        public IntPtr lpReserved2;
        public IntPtr hStdInput;
        public IntPtr hStdOutput;
        public IntPtr hStdError;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PROCESS_INFORMATION
    {
        public IntPtr hProcess;
        public IntPtr hThread;
        public int dwProcessId;
        public int dwThreadId;
    }

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool LogonUser(
        string lpszUsername, string lpszDomain, string lpszPassword,
        int dwLogonType, int dwLogonProvider, out SafeAccessTokenHandle phToken);

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool CreateProcessWithLogonW(
        string user, string domain, string password, uint dwLogonFlags,
        string lpApplicationName, StringBuilder lpCommandLine,
        uint dwCreationFlags, IntPtr lpEnvironment, string lpCurrentDirectory,
        ref STARTUPINFO lpStartupInfo, out PROCESS_INFORMATION lpProcessInformation);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint WaitForSingleObject(IntPtr hHandle, uint dwMilliseconds);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetExitCodeProcess(IntPtr hProcess, out uint lpExitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr hObject);

    private static readonly Dictionary<int, IntPtr> ProcessHandles = new Dictionary<int, IntPtr>();

    public static int Start(string user, string domain, string password, string encodedCommand)
    {
        var powershell = System.IO.Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.Windows),
            "System32", "WindowsPowerShell", "v1.0", "powershell.exe");
        SafeAccessTokenHandle token;
        if (!LogonUser(user, domain, password, LOGON32_LOGON_INTERACTIVE,
                LOGON32_PROVIDER_DEFAULT, out token))
            throw new System.ComponentModel.Win32Exception(
                Marshal.GetLastWin32Error(), "LogonUser failed for the temporary local standard account.");

        using (token)
        {
            var startup = new STARTUPINFO();
            startup.cb = checked((uint)Marshal.SizeOf(typeof(STARTUPINFO)));
            PROCESS_INFORMATION processInfo;
            var commandText = "\"" + powershell + "\" -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand " + encodedCommand;
            // CreateProcessWithLogonW may modify lpCommandLine in place. Give
            // the native API a writable buffer with spare capacity and let it
            // resolve the executable from argv[0].
            var commandLine = new StringBuilder(commandText, commandText.Length + 1024);
            var workingDirectory = Environment.GetFolderPath(Environment.SpecialFolder.Windows);

            if (!CreateProcessWithLogonW(
                    user, domain, password, 0, null, commandLine,
                    0, IntPtr.Zero, workingDirectory,
                    ref startup, out processInfo))
            {
                var error = Marshal.GetLastWin32Error();
                throw new System.ComponentModel.Win32Exception(
                    error, "CreateProcessWithLogonW failed for the temporary local standard account (Win32 " + error + ").");
            }

            CloseHandle(processInfo.hThread);
            lock (ProcessHandles) ProcessHandles.Add(processInfo.dwProcessId, processInfo.hProcess);
            return processInfo.dwProcessId;
        }
    }

    public static int Wait(int processId)
    {
        IntPtr processHandle;
        lock (ProcessHandles)
        {
            if (!ProcessHandles.TryGetValue(processId, out processHandle))
                throw new InvalidOperationException("Unknown standard-user process " + processId + ".");
            ProcessHandles.Remove(processId);
        }

        try
        {
            var waitResult = WaitForSingleObject(processHandle, 90000);
            if (waitResult == WAIT_TIMEOUT)
                throw new TimeoutException("Standard-user process did not finish.");
            if (waitResult != WAIT_OBJECT_0)
                throw new System.ComponentModel.Win32Exception(
                    Marshal.GetLastWin32Error(), "WaitForSingleObject failed for the standard-user process.");
            uint exitCode;
            if (!GetExitCodeProcess(processHandle, out exitCode))
                throw new System.ComponentModel.Win32Exception(
                    Marshal.GetLastWin32Error(), "GetExitCodeProcess failed for the standard-user process.");
            return unchecked((int)exitCode);
        }
        finally
        {
            CloseHandle(processHandle);
        }
    }
}
'@
        function New-StandardUserCommand([string]$body) {
            $script = '$identity = [Security.Principal.WindowsIdentity]::GetCurrent(); $principal = [Security.Principal.WindowsPrincipal]::new($identity); if ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { exit 90 }; ' + $body
            return [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($script))
        }
        function Invoke-StandardUserDirectoryCreate([string]$targetPath) {
            $safePath = $targetPath.Replace("'", "''")
            $encoded = New-StandardUserCommand "try { [IO.Directory]::CreateDirectory('$safePath') | Out-Null; exit 0 } catch { exit 5 }"
            $process = [ControllerHubAclFixtureIdentity]::Start($testUser, $env:COMPUTERNAME, $testPassword, $encoded)
            $exitCode = [ControllerHubAclFixtureIdentity]::Wait($process)
            if ($exitCode -eq 5) { throw [UnauthorizedAccessException]::new('Standard user was denied directory creation.') }
            if ($exitCode -ne 0) { throw "Standard-user process failed with exit code $exitCode." }
        }
        function Start-StandardUserDirectoryCreate([string]$targetPath) {
            $safePath = $targetPath.Replace("'", "''")
            $encoded = New-StandardUserCommand "try { [IO.Directory]::CreateDirectory('$safePath') | Out-Null; exit 0 } catch { exit 5 }"
            return [ControllerHubAclFixtureIdentity]::Start($testUser, $env:COMPUTERNAME, $testPassword, $encoded)
        }
        function Wait-StandardUserDirectoryCreate([int]$process) {
            return [ControllerHubAclFixtureIdentity]::Wait($process)
        }
        function Test-StandardUserCanCreateChild([string]$targetPath) {
            $safePath = $targetPath.Replace("'", "''")
            $encoded = New-StandardUserCommand "try { [IO.Directory]::CreateDirectory('$safePath') | Out-Null; exit 0 } catch { exit 5 }"
            $process = [ControllerHubAclFixtureIdentity]::Start($testUser, $env:COMPUTERNAME, $testPassword, $encoded)
            return ([ControllerHubAclFixtureIdentity]::Wait($process) -eq 0)
        }
        Assert-TrustedDirectoryParent $programDataTarget
        Invoke-StandardUserDirectoryCreate $programDataTarget
        $programDataOwner = (Get-Acl -LiteralPath $programDataTarget).GetOwner([System.Security.Principal.SecurityIdentifier]).Value
        if ($programDataOwner -eq $admins.Value) { throw 'ProgramData target was not created by the standard user.' }
        $rejected = $false
        try { Protect-Directory $programDataTarget } catch { $rejected = $true }
        if (-not $rejected) { throw 'Production guard accepted a directory created by a separate standard-user process.' }
        if ((Get-Acl -LiteralPath $programDataTarget).GetOwner([System.Security.Principal.SecurityIdentifier]).Value -ne $programDataOwner) { throw 'Production guard changed the standard-user directory owner.' }
        $script:programDataRacePath = $racePath
        $script:programDataRaceInjected = $false
        function Test-Path {
            param([string]$LiteralPath)
            if (-not $script:programDataRaceInjected -and [string]::Equals($LiteralPath, $script:programDataRacePath, [System.StringComparison]::OrdinalIgnoreCase)) {
                $script:programDataRaceInjected = $true
                Invoke-StandardUserDirectoryCreate $LiteralPath
                return $false
            }
            Microsoft.PowerShell.Management\Test-Path -LiteralPath $LiteralPath
        }
        $rejected = $false
        try { Protect-Directory $racePath } catch { $rejected = $true }
        Remove-Item Function:\Test-Path -ErrorAction SilentlyContinue
        if (-not $script:programDataRaceInjected -or -not $rejected) { throw 'Real standard-user process creation race was not rejected.' }
        if ((Get-Acl -LiteralPath $racePath).GetOwner([System.Security.Principal.SecurityIdentifier]).Value -eq $admins.Value) { throw 'Production guard changed ownership of the raced directory.' }

        # Exercise the actual check/create/protect sequence concurrently with
        # a separate standard-user Windows process and primary logon token. Either the user wins creation and
        # production must reject the user-owned directory, or the elevated
        # path wins and the user must be unable to create anything beneath it.
        for ($iteration = 0; $iteration -lt 12; $iteration++) {
            $concurrentPath = Join-Path $env:ProgramData ('ControllerHub-concurrent-' + [Guid]::NewGuid().ToString('N'))
            $concurrentChild = Join-Path $concurrentPath 'unprivileged-child'
            $userTask = Start-StandardUserDirectoryCreate $concurrentPath
            $guardRejected = $false
            try { Protect-Directory $concurrentPath } catch { $guardRejected = $true }
            $userExitCode = Wait-StandardUserDirectoryCreate $userTask
            if ($userExitCode -notin @(0, 5)) {
                throw "Standard-user race process failed with exit code $userExitCode (iteration $iteration)."
            }
            if (-not (Test-Path -LiteralPath $concurrentPath -PathType Container)) {
                throw "Concurrent ProgramData race did not leave a verifiable directory (iteration $iteration)."
            }
            $concurrentOwner = (Get-Acl -LiteralPath $concurrentPath).GetOwner(
                [System.Security.Principal.SecurityIdentifier]).Value
            if ($concurrentOwner -eq $admins.Value) {
                if ($guardRejected) {
                    throw "Production guard rejected its own protected directory after winning the concurrent race (iteration $iteration)."
                }
                if (Test-StandardUserCanCreateChild $concurrentChild) {
                    throw "Standard user created a child inside the concurrently protected directory (iteration $iteration)."
                }
            } elseif (-not $guardRejected) {
                throw "Production guard accepted a standard-user-owned directory in the concurrent race (iteration $iteration)."
            }
            Remove-Item -LiteralPath $concurrentPath -Force -Recurse -ErrorAction Stop
        }
    }
    finally {
        Remove-Item Function:\Test-Path -ErrorAction SilentlyContinue
        Remove-Item -LiteralPath $programDataTarget -Force -Recurse -ErrorAction SilentlyContinue
        Remove-Item -LiteralPath $racePath -Force -Recurse -ErrorAction SilentlyContinue
        if ($userCreated) { & (Join-Path (Join-Path $env:SystemRoot 'System32') 'net.exe') user $testUser /delete | Out-Null; if ($LASTEXITCODE -ne 0) { throw 'Could not remove temporary standard-user account.' } }
    }
    # A junction in the validated parent chain must be rejected. Removing the
    # rejected junction must not remove or alter its target.
    $junctionTarget = Join-Path $testDirectory 'junction-target'
    $junctionPath = Join-Path $testDirectory 'junction-parent'
    [System.IO.Directory]::CreateDirectory($junctionTarget) | Out-Null
    $marker = Join-Path $junctionTarget 'must-survive.txt'
    [System.IO.File]::WriteAllText($marker, 'target-preserved')
    $mklinkCommand = 'mklink /J "' + $junctionPath + '" "' + $junctionTarget + '"'
    & $env:ComSpec /d /c $mklinkCommand | Out-Null
    if (-not (Test-Path -LiteralPath $junctionPath) -or
        ((Get-Item -LiteralPath $junctionPath -Force).Attributes -band [System.IO.FileAttributes]::ReparsePoint) -eq 0) {
        throw 'Could not create the parent-junction race fixture.'
    }
    $rejected = $false
    try { Assert-TrustedDirectoryParent (Join-Path $junctionPath 'ControllerHub') }
    catch { $rejected = $true }
    if (-not $rejected) { throw 'A junction in the ProgramData parent chain was accepted.' }
    # Remove the reparse-point entry through the native directory-link
    # operation. PowerShell's recursive provider can traverse a junction while
    # cleaning the enclosing fixture, even after the link check has completed.
    & $env:ComSpec /d /c ('rmdir "' + $junctionPath + '"')
    if ($LASTEXITCODE -ne 0) { throw 'Could not remove the rejected junction entry.' }
    if ((Test-Path -LiteralPath $junctionPath) -or
        -not (Test-Path -LiteralPath $marker -PathType Leaf) -or
        [System.IO.File]::ReadAllText($marker) -ne 'target-preserved') {
        throw 'Junction cleanup modified or removed its target.'
    }

    Write-Output 'PROGRAMDATA_PARENT_GUARD_FIXTURE_PASS'
}
finally {
    # The fixture deliberately installs adversarial inherited ACLs. Restore
    # an explicit administrator-owned cleanup ACL only after all assertions
    # have completed, then remove the now-link-free test tree.
    $cleanupAcl = New-Object System.Security.AccessControl.DirectorySecurity
    $cleanupAcl.SetAccessRuleProtection($true, $false)
    $cleanupAcl.SetOwner($admins)
    $cleanupAcl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new(
        $admins, [System.Security.AccessControl.FileSystemRights]::FullControl,
        [System.Security.AccessControl.InheritanceFlags]::ContainerInherit -bor [System.Security.AccessControl.InheritanceFlags]::ObjectInherit,
        [System.Security.AccessControl.PropagationFlags]::None,
        [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    $cleanupAcl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new(
        [System.Security.Principal.SecurityIdentifier]::new('S-1-5-18'),
        [System.Security.AccessControl.FileSystemRights]::FullControl,
        [System.Security.AccessControl.InheritanceFlags]::ContainerInherit -bor [System.Security.AccessControl.InheritanceFlags]::ObjectInherit,
        [System.Security.AccessControl.PropagationFlags]::None,
        [System.Security.AccessControl.AccessControlType]::Allow)) | Out-Null
    Set-Acl -LiteralPath $testDirectory -AclObject $cleanupAcl
    Remove-Item -LiteralPath $testDirectory -Force -Recurse -ErrorAction Stop
}
# PowerShell can otherwise propagate a stale native-command exit code from
# fixture setup/cleanup even after the assertions completed successfully.
exit 0`;
  if (process.platform === 'win32') {
    const recoveryAclIntegrationScript = aclIntegrationScript
      .replace(programDataAclGuards, () => recoveryProgramDataAclGuards)
      .replace('PROGRAMDATA_PARENT_GUARD_FIXTURE_PASS', 'PROGRAMDATA_RECOVERY_GUARD_FIXTURE_PASS');
    for (const [label, script, passMarker] of [
      ['initial staging', aclIntegrationScript, /PROGRAMDATA_PARENT_GUARD_FIXTURE_PASS/],
      ['recovery', recoveryAclIntegrationScript, /PROGRAMDATA_RECOVERY_GUARD_FIXTURE_PASS/],
    ]) {
      const scriptDirectory = mkdtempSync(join(tmpdir(), 'controller-hub-acl-integration-'));
      const scriptPath = join(scriptDirectory, label.replace(/[^a-z0-9-]/gi, '-') + '.ps1');
      try {
        writeFileSync(scriptPath, script, 'utf8');
        const aclResult = spawnSync('pwsh.exe', [
          '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', scriptPath,
        ], { encoding: 'utf8', timeout: 90000, maxBuffer: 8 * 1024 * 1024 });
        assert.equal(aclResult.status, 0,
          `production ProgramData ${label} ACL guard integration failed: ${aclResult.stdout ?? ''}\\n${aclResult.stderr ?? ''}\\nspawn error: ${aclResult.error?.stack ?? 'none'}`);
        assert.match(aclResult.stdout, passMarker);
      } finally {
        rmSync(scriptDirectory, { recursive: true, force: true });
      }
    }
  }
  assert.match(hidhideSetup, /using var installerGuard = HidHideMask\.OpenProtectedProgramFilesExecutable\(installerPath\)/);
  assert.match(hidhideSetup, /using var executableGuard = HidHideMask\.OpenProtectedProgramFilesExecutable\(executable\)/);
  assert.match(hidhideSetup, /new ProcessStartInfo\(executable\)[\s\S]*?WorkingDirectory = executableDirectory/,
    'HidHide setup probes must run from the trusted executable directory');
  assert.match(program, /using var uninstallerGuard = HidHideMask\.OpenProtectedProgramFilesExecutable\(expected\)/);
  assert.match(helper, /EnsureProtectedProgramFilesExecutable/);
  assert.match(helper, /IsExpectedControllerHubAppPath/);
  assert.match(helper, /SelfTestAppInstallIdentityRequiresExactStableOrDevExecutable/);
});

test('development updates require an explicit publish marker or manual dispatch', () => {
  const workflow = readFileSync(resolve('.github/workflows/dev-update.yml'), 'utf8');
  assert.match(
    workflow,
    /publish-development-update:\s*\r?\n[\s\S]*?if: \(github\.event_name == 'workflow_dispatch' && inputs\.publish == true\) \|\| \(github\.event_name == 'push' && contains\(github\.event\.head_commit\.message, '\[publish-dev\]'\)\)/,
  );
});

test('manual development dispatch validates without publishing by default', () => {
  const workflow = readFileSync(resolve('.github/workflows/dev-update.yml'), 'utf8');
  assert.match(
    workflow,
    /validate-development-dispatch:\s*\r?\n[\s\S]*?if: github\.event_name == 'workflow_dispatch' && inputs\.publish != true/,
  );
  assert.match(workflow, /validate-development-dispatch:[\s\S]*?cargo test --locked --manifest-path src-tauri\/Cargo\.toml --features fivem-telemetry/);
  assert.match(workflow, /publish-development-update:[\s\S]*?inputs\.publish == true/);
});

test('development publish workflow ends cleanly after recording its version tag', () => {
  const workflow = readFileSync(resolve('.github/workflows/dev-update.yml'), 'utf8').trimEnd();
  assert.ok(workflow.endsWith('git push origin $tag'), 'workflow must end after pushing the version tag');
});

test('stable updater build cannot invoke the FiveM-only shutdown command', () => {
  const app = readFileSync(resolve('src/App.tsx'), 'utf8');
  const updaterStart = app.indexOf('const installAvailableUpdate = async () => {');
  const updaterEnd = app.indexOf('const connected =', updaterStart);
  assert.ok(updaterStart >= 0 && updaterEnd > updaterStart, 'updater handler must exist');
  const updater = app.slice(updaterStart, updaterEnd);
  assert.doesNotMatch(updater, /start_fivem_xinput|stop_fivem_xinput/);
  assert.match(updater, /if \(XINPUT_ENABLED\)\s*\{\s*await invoke\("stop_xinput_compatibility"\);\s*\}/);
  const release = readFileSync(resolve('.github/workflows/release.yml'), 'utf8');
  assert.match(release, /VITE_FIVEM_ENABLED:\s*"false"/);
  assert.doesNotMatch(release, /--features fivem-xinput/);
  assert.match(release, /uses: \.\/\.github\/actions\/build-xinput-helper/);
  assert.match(release, /--features xinput-compatibility/);
  const releaseConfig = JSON.parse(readFileSync(resolve('src-tauri/tauri.release.conf.json'), 'utf8'));
  assert.ok(releaseConfig.bundle.resources.includes('resources/controller-hub-xinput-helper.exe'));
  assert.ok(releaseConfig.bundle.resources.includes('resources/HIDMaestroUninstall.exe'));
});

test('game process detection uses native snapshots and titlebar supports explicit dragging', () => {
  const detection = readFileSync(resolve('src-tauri/src/games/detection.rs'), 'utf8');
  const processLifecycle = readFileSync(resolve('src-tauri/src/games/process_lifecycle_adapter.rs'), 'utf8');
  assert.match(detection, /process_lifecycle_adapter::enumerate_running_processes/);
  assert.doesNotMatch(detection, /Command::new\("tasklist"\)/);
  assert.match(processLifecycle, /CreateToolhelp32Snapshot/);
  const app = readFileSync(resolve('src/App.tsx'), 'utf8');
  assert.match(app, /appWindow\.startDragging\(\)/);
});

test('every Rust feature-matrix command fails immediately when its test run fails', () => {
  const workflows = [
    '.github/workflows/build-windows.yml',
    '.github/workflows/dev-update.yml',
    '.github/workflows/release.yml',
  ];
  for (const relativePath of workflows) {
    const lines = readFileSync(resolve(relativePath), 'utf8').split(/\r?\n/);
    const commands = lines
      .map((line, index) => ({ line: line.trim(), index }))
      .filter(({ line }) => line.startsWith('cargo test --locked --manifest-path src-tauri/Cargo.toml'));
    assert.ok(commands.length > 0, relativePath + ' must contain a Rust feature matrix');
    for (const command of commands) {
      const next = lines[command.index + 1] ?? '';
      assert.match(
        next,
        /^\s+if \(\$LASTEXITCODE -ne 0\) \{ exit \$LASTEXITCODE \}$/,
        relativePath + ' must stop after a failed cargo test at line ' + (command.index + 1),
      );
    }
  }
});

test('startup relaunch selects only the exact matching stable or development install executable', () => {
  const main = readFileSync(resolve('src-tauri/src/main.rs'), 'utf8');
  const identity = readFileSync(resolve('src-tauri/src/install_identity.rs'), 'utf8');
  assert.match(main, /windows_program_files_root\(\)/);
  assert.match(main, /expected_executable_path\(&program_files, VERSION\)/);
  assert.match(main, /is_expected_install_executable/);
  assert.match(main, /if expected\.is_file\(\)/);
  assert.doesNotMatch(main, /var_os\("Program(?:W6432|Files)"\)/);
  assert.match(identity, /SHGetKnownFolderPath/);
  assert.match(identity, /FOLDERID_PROGRAM_FILES_X64/);
  assert.match(main, /Die erwartete \{\}-Per-Machine-Installation wurde nicht gefunden/);
  assert.match(identity, /version\.contains\("-dev\."\)/);
  assert.match(identity, /"Controller Hub Dev"/);
  assert.match(identity, /"Controller Hub"/);
  assert.match(identity, /APP_EXECUTABLE_NAME: &str = "Controller Hub\.exe"/);
  assert.doesNotMatch(main, /starts_with\(/);
  assert.doesNotMatch(main, /expected_install_dir\.join\(file_name\)/);
});

test('ProgramData adversarial ACL fixtures launch separate standard-user Windows processes', () => {
  const source = readFileSync(resolve('scripts/workflow-preflight.test.mjs'), 'utf8');
  assert.match(source, /LogonUser\(user, domain, password, LOGON32_LOGON_INTERACTIVE/);
  assert.match(source, /CreateProcessWithLogonW\(/);
  assert.match(source, /separate standard-user Windows process/);
  assert.match(source, /CreateProcessWithLogonW\(/);
  assert.match(source, /Environment\.GetFolderPath\(Environment\.SpecialFolder\.Windows\)/);
  assert.doesNotMatch(source, /ProcessStartInfo\(powershell\)/);
  assert.match(source, /separate standard-user Windows process and primary logon token/);
  assert.match(source, /Standard-user process failed with exit code/);
});

test('development Windows validation installs and launches the built NSIS package', () => {
  const workflow = readFileSync(resolve('.github/workflows/build-windows.yml'), 'utf8');
  const smoke = readFileSync(resolve('scripts/verify-installed-dev-package.ps1'), 'utf8');
  assert.match(workflow, /Install and verify the actual development package/);
  assert.match(workflow, /verify-installed-dev-package\.ps1/);
  assert.match(smoke, /Start-Process -FilePath \$installer -ArgumentList '\/S' -Wait -PassThru/);
  assert.match(smoke, /HELPER_SHA256/);
  assert.match(smoke, /INSTALLED_ACL_CHECK_PASS/);
  assert.match(smoke, /INSTALLED_APP_START_PASS/);
  assert.match(smoke, /INSTALLED_PACKAGE_SMOKE_PASS/);
});
