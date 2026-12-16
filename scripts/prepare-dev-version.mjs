import { readFileSync, renameSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';

function fail(message) {
  console.error('prepare-dev-version: ' + message);
  process.exit(1);
}

const base = process.argv[2]?.trim();
const run = process.env.GITHUB_RUN_NUMBER;
const attempt = process.env.GITHUB_RUN_ATTEMPT;
if (!/^\d+\.\d+\.\d+$/.test(base || '')) fail('base version must be stable SemVer, e.g. 0.2.0.');
if (!/^\d+$/.test(run || '') || Number(run) < 1) fail('GITHUB_RUN_NUMBER must be positive.');
if (!/^\d+$/.test(attempt || '') || Number(attempt) < 1) fail('GITHUB_RUN_ATTEMPT must be positive.');
const version = base + '-dev.' + run + '.' + attempt;

function json(path) {
  try { return JSON.parse(readFileSync(resolve(path), 'utf8')); }
  catch (error) { fail('cannot read ' + path + ': ' + error.message); }
}
const pkg = json('package.json');
const npmLock = json('package-lock.json');
const tauri = json('src-tauri/tauri.conf.json');
if (npmLock.lockfileVersion !== 3 || !npmLock.packages?.['']) fail('package-lock.json must be lockfile v3 with a root package entry.');
if (npmLock.name !== pkg.name || npmLock.packages[''].name !== pkg.name) fail('package.json and package-lock.json package names differ.');
let cargoToml;
let cargoLock;
try {
  cargoToml = readFileSync(resolve('src-tauri/Cargo.toml'), 'utf8');
  cargoLock = readFileSync(resolve('src-tauri/Cargo.lock'), 'utf8');
} catch (error) { fail('cannot read Cargo manifests: ' + error.message); }
const tomlPackage = cargoToml.match(/^\[package\][\s\S]*?^name\s*=\s*"([^"]+)"[\s\S]*?^version\s*=\s*"([^"]+)"/m);
const lockPackage = cargoLock.match(/^\[\[package\]\]\r?\nname = "controller-hub"\r?\nversion = "([^"]+)"/m);
if (!tomlPackage || tomlPackage[1] !== 'controller-hub' || !lockPackage) fail('cannot locate controller-hub package versions in Cargo files.');
const versions = [pkg.version, npmLock.version, npmLock.packages[''].version, tauri.version, tomlPackage[2], lockPackage[1]];
if (versions.some((value) => value !== versions[0])) fail('source manifests and lockfiles are out of sync: ' + versions.join(', '));

pkg.version = version;
npmLock.version = version;
npmLock.packages[''].version = version;
tauri.version = version;
const nextToml = cargoToml.replace(/(^\[package\][\s\S]*?^version\s*=\s*")[^"]+("[\s\S]*)/m, '$1' + version + '$2');
const nextLock = cargoLock.replace(/(^\[\[package\]\]\r?\nname = "controller-hub"\r?\nversion = ")[^"]+("\r?\n)/m, '$1' + version + '$2');
if (nextToml === cargoToml || nextLock === cargoLock) fail('Cargo version fields could not be updated.');
const files = [
  ['package.json', JSON.stringify(pkg, null, 2) + '\n'],
  ['package-lock.json', JSON.stringify(npmLock, null, 2) + '\n'],
  ['src-tauri/tauri.conf.json', JSON.stringify(tauri, null, 2) + '\n'],
  ['src-tauri/Cargo.toml', nextToml],
  ['src-tauri/Cargo.lock', nextLock],
];
if (JSON.parse(files[0][1]).version !== version || JSON.parse(files[1][1]).packages[''].version !== version || JSON.parse(files[2][1]).version !== version) fail('generated JSON version validation failed.');
for (const [path, fileContent] of files) writeFileSync(resolve(path + '.controller-hub-tmp'), fileContent, 'utf8');
try {
  for (const [path] of files) renameSync(resolve(path + '.controller-hub-tmp'), resolve(path));
} catch (error) { fail('could not replace generated version files: ' + error.message); }
process.stdout.write(version);
