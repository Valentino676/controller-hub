import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

function fail(message) {
  console.error('validate-release-version: ' + message);
  process.exit(1);
}

const tag = process.env.RELEASE_TAG;
if (!tag || !/^v1\.\d+\.\d+$/.test(tag)) {
  fail('Public release tags must use v1.x.x; 0.x versions are reserved for development builds.');
}
const expected = tag.slice(1);

function readJson(path) {
  try {
    return JSON.parse(readFileSync(resolve(path), 'utf8'));
  } catch (error) {
    fail('cannot read valid JSON from ' + path + ': ' + error.message);
  }
}

const packageJson = readJson('package.json');
const packageLock = readJson('package-lock.json');
const tauri = readJson('src-tauri/tauri.conf.json');
if (packageLock.lockfileVersion !== 3 || !packageLock.packages?.['']) {
  fail('package-lock.json must use lockfileVersion 3 and contain the root package entry.');
}
if (packageLock.name !== packageJson.name || packageLock.packages[''].name !== packageJson.name) {
  fail('package.json and package-lock.json package names do not match.');
}

let cargoToml;
let cargoLock;
try {
  cargoToml = readFileSync(resolve('src-tauri/Cargo.toml'), 'utf8');
  cargoLock = readFileSync(resolve('src-tauri/Cargo.lock'), 'utf8');
} catch (error) {
  fail('cannot read Cargo manifests: ' + error.message);
}

const cargoName = cargoToml.match(/^\[package\][\s\S]*?^name\s*=\s*"([^"]+)"/m)?.[1];
const cargoTomlVersion = cargoToml.match(/^\[package\][\s\S]*?^version\s*=\s*"([^"]+)"/m)?.[1];
const cargoLockVersion = cargoLock.match(/^\[\[package\]\]\r?\nname = "controller-hub"\r?\nversion = "([^"]+)"/m)?.[1];
if (cargoName !== 'controller-hub' || !cargoTomlVersion || !cargoLockVersion) {
  fail('could not read the controller-hub package name/version from Cargo.toml or Cargo.lock.');
}

const versions = [
  packageJson.version,
  packageLock.version,
  packageLock.packages[''].version,
  tauri.version,
  cargoTomlVersion,
  cargoLockVersion,
];
if (versions.some((version) => version !== expected)) {
  fail('tag ' + tag + ' does not match all manifests and lockfiles: ' + versions.join(', ') + '.');
}

process.stdout.write('Stable release versions match ' + tag + '.\n');
