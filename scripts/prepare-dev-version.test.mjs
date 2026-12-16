import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { spawnSync } from 'node:child_process';
import { test } from 'node:test';

const scriptPath = resolve('scripts/prepare-dev-version.mjs');

function createFixture() {
  const directory = mkdtempSync(join(tmpdir(), 'controller-hub-version-test-'));
  mkdirSync(join(directory, 'src-tauri'));
  writeFileSync(join(directory, 'package.json'), JSON.stringify({ name: 'controller-hub', version: '0.1.2' }));
  writeFileSync(join(directory, 'package-lock.json'), JSON.stringify({
    name: 'controller-hub',
    version: '0.1.2',
    lockfileVersion: 3,
    packages: { '': { name: 'controller-hub', version: '0.1.2' } },
  }));
  writeFileSync(join(directory, 'src-tauri/tauri.conf.json'), JSON.stringify({ version: '0.1.2' }));
  writeFileSync(join(directory, 'src-tauri/Cargo.toml'), '[package]\nname = "controller-hub"\nversion = "0.1.2"\nedition = "2021"\n');
  writeFileSync(join(directory, 'src-tauri/Cargo.lock'), 'version = 4\n\n[[package]]\nname = "controller-hub"\nversion = "0.1.2"\n');
  return directory;
}

function run(directory, args = ['0.2.0'], runNumber = '37', runAttempt = '1') {
  return spawnSync(process.execPath, [scriptPath, ...args], {
    cwd: directory,
    encoding: 'utf8',
    env: { ...process.env, GITHUB_RUN_NUMBER: runNumber, GITHUB_RUN_ATTEMPT: runAttempt },
  });
}

test('updates every manifest and lockfile to the same increasing development version', () => {
  const directory = createFixture();
  try {
    const result = run(directory);
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout, '0.2.0-dev.37.1');

    const packageJson = JSON.parse(readFileSync(join(directory, 'package.json'), 'utf8'));
    const packageLock = JSON.parse(readFileSync(join(directory, 'package-lock.json'), 'utf8'));
    const tauri = JSON.parse(readFileSync(join(directory, 'src-tauri/tauri.conf.json'), 'utf8'));
    const cargoToml = readFileSync(join(directory, 'src-tauri/Cargo.toml'), 'utf8');
    const cargoLock = readFileSync(join(directory, 'src-tauri/Cargo.lock'), 'utf8');

    assert.equal(packageJson.version, '0.2.0-dev.37.1');
    assert.equal(packageLock.version, '0.2.0-dev.37.1');
    assert.equal(packageLock.packages[''].version, '0.2.0-dev.37.1');
    assert.equal(tauri.version, '0.2.0-dev.37.1');
    assert.match(cargoToml, /^version = "0\.2\.0-dev\.37\.1"$/m);
    assert.match(cargoLock, /^version = "0\.2\.0-dev\.37\.1"$/m);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test('rejects mismatched source lockfiles before changing any file', () => {
  const directory = createFixture();
  try {
    const cargoLockPath = join(directory, 'src-tauri/Cargo.lock');
    writeFileSync(cargoLockPath, 'version = 4\n\n[[package]]\nname = "controller-hub"\nversion = "9.9.9"\n');
    const before = readFileSync(join(directory, 'package.json'), 'utf8');
    const result = run(directory);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /out of sync/);
    assert.equal(readFileSync(join(directory, 'package.json'), 'utf8'), before);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test('rejects invalid base versions and missing run metadata', () => {
  const directory = createFixture();
  try {
    const invalidVersion = run(directory, ['0.2'], '37', '1');
    assert.notEqual(invalidVersion.status, 0);
    assert.match(invalidVersion.stderr, /stable SemVer/);

    const missingAttempt = run(directory, ['0.2.0'], '37', '');
    assert.notEqual(missingAttempt.status, 0);
    assert.match(missingAttempt.stderr, /GITHUB_RUN_ATTEMPT/);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});
