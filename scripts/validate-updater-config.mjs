import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

function fail(message) {
  console.error('validate-updater-config: ' + message);
  process.exit(1);
}

const channel = process.argv[2];
if (!['dev', 'release'].includes(channel)) {
  fail('usage: node scripts/validate-updater-config.mjs <dev|release>');
}

function loadConfig(path) {
  try {
    return JSON.parse(readFileSync(resolve(path), 'utf8'));
  } catch (error) {
    fail('cannot read valid JSON from ' + path + ': ' + error.message);
  }
}

const base = loadConfig('src-tauri/tauri.conf.json');
const dev = loadConfig('src-tauri/tauri.dev.conf.json');
const devValidation = loadConfig('src-tauri/tauri.dev-validation.conf.json');
const compatibilityTest = loadConfig('src-tauri/tauri.compatibility-test.conf.json');
const release = loadConfig('src-tauri/tauri.release.conf.json');
const fivemTest = loadConfig('src-tauri/tauri.fivem-test.conf.json');
const configs = [base, dev, devValidation, compatibilityTest, release, fivemTest];

if (
  base.identifier !== 'com.controllerhub.desktop' ||
  dev.identifier !== 'com.controllerhub.desktop.dev' ||
  devValidation.identifier !== dev.identifier ||
  compatibilityTest.identifier !== dev.identifier ||
  fivemTest.identifier !== dev.identifier
) {
  fail('stable and development builds must use distinct, explicitly assigned application identifiers.');
}
if (
  base.productName !== 'Controller Hub' ||
  dev.productName !== 'Controller Hub Dev' ||
  devValidation.productName !== dev.productName ||
  compatibilityTest.productName !== dev.productName ||
  fivemTest.productName !== dev.productName
) {
  fail('stable and development builds must use distinct product names.');
}
if (devValidation.bundle?.createUpdaterArtifacts !== false) {
  fail('unsigned development validation config must disable updater artifact signing.');
}
if (compatibilityTest.bundle?.createUpdaterArtifacts !== false) {
  fail('unsigned compatibility test config must disable updater artifact signing.');
}

for (const [index, config] of configs.entries()) {
  if (config.plugins?.updater?.requireSignedVersion !== true) {
    fail('requireSignedVersion must be true in updater config ' + (index + 1) + '.');
  }
}

const publicKeys = configs.map((config) => config.plugins.updater.pubkey);
if (publicKeys.some((key) => typeof key !== 'string' || key.length === 0) || new Set(publicKeys).size !== 1) {
  fail('base, development and release configurations must use the same non-empty updater public key.');
}

const installerHookPaths = configs.map((config) => config.bundle?.windows?.nsis?.installerHooks);
if (
  installerHookPaths.some((hook) => hook !== "./windows/installer-hooks.nsh") ||
  new Set(installerHookPaths).size !== 1
) {
  fail("base, development and release installers must use the shared NSIS updater-exit hook.");
}

let installerHook;
try {
  installerHook = readFileSync(resolve("src-tauri", installerHookPaths[0]), "utf8");
} catch (error) {
  fail("cannot read the configured NSIS installer hook: " + error.message);
}

if (!installerHook.includes("!macro NSIS_HOOK_PREINSTALL") || !installerHook.includes("!macroend")) {
  fail("configured NSIS installer hook must define NSIS_HOOK_PREINSTALL.");
}

const encodedKey = publicKeys[0];
const decodedKey = Buffer.from(encodedKey, 'base64');
if (decodedKey.toString('base64') !== encodedKey) {
  fail('updater public key is not canonical Base64.');
}
const keyLines = decodedKey.toString('utf8').split(/\r?\n/).filter(Boolean);
if (
  keyLines.length < 2 ||
  !/^untrusted comment: minisign public key: [A-F0-9]{16}$/.test(keyLines[0]) ||
  !/^R[A-Za-z0-9+/]+={0,2}$/.test(keyLines[1])
) {
  fail('decoded updater public key is not a valid minisign .pub file header and key line.');
}

const stableEndpoints = base.plugins.updater.endpoints ?? [];
if (
  stableEndpoints.length !== 1 ||
  !stableEndpoints[0].startsWith('https://') ||
  !stableEndpoints[0].endsWith('/releases/latest/download/latest.json')
) {
  fail('base updater endpoint must be the HTTPS stable latest.json release endpoint.');
}

const devEndpoints = dev.plugins.updater.endpoints ?? [];
if (
  devEndpoints.length !== 1 ||
  !devEndpoints[0].startsWith('https://') ||
  !devEndpoints[0].endsWith('/releases/download/dev/latest.json')
) {
  fail('development updater endpoint must target the dedicated HTTPS dev release.');
}

const devValidationEndpoints = devValidation.plugins?.updater?.endpoints ?? [];
if (
  devValidationEndpoints.length !== 1 ||
  devValidationEndpoints[0] !== devEndpoints[0]
) {
  fail('unsigned universal development validation build must use the dedicated dev update endpoint.');
}

const compatibilityTestEndpoints = compatibilityTest.plugins?.updater?.endpoints ?? [];
if (
  compatibilityTestEndpoints.length !== 1 ||
  compatibilityTestEndpoints[0] !== devEndpoints[0]
) {
  fail('unsigned compatibility test build must use the dedicated dev update endpoint.');
}

const fivemEndpoints = fivemTest.plugins?.updater?.endpoints ?? [];
if (
  fivemEndpoints.length !== 1 ||
  !fivemEndpoints[0].startsWith('https://') ||
  !fivemEndpoints[0].endsWith('/releases/download/dev/latest.json')
) {
  fail('FiveM test installer must target the dedicated development update channel.');
}

if (channel === 'release' && (release.plugins.updater.endpoints ?? []).length > 0) {
  fail('release overlay must inherit the stable updater endpoint from the base configuration.');
}

process.stdout.write('Updater configuration OK (' + channel + ' channel).\n');
