import { readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';

function fail(message) {
  console.error('validate-signing-key-match: ' + message);
  process.exit(1);
}

const signaturePath = process.argv[2];
if (!signaturePath) {
  fail('usage: node scripts/validate-signing-key-match.mjs <signature-file>');
}

let config;
try {
  config = JSON.parse(readFileSync(resolve('src-tauri/tauri.conf.json'), 'utf8'));
} catch (error) {
  fail('cannot read base Tauri configuration: ' + error.message);
}

const encodedPublicKey = config.plugins?.updater?.pubkey;
if (typeof encodedPublicKey !== 'string' || !encodedPublicKey) {
  fail('updater public key is missing from src-tauri/tauri.conf.json.');
}

let signatureText;
try {
  signatureText = readFileSync(resolve(signaturePath), 'utf8').trim();
} catch (error) {
  fail('cannot read generated test signature: ' + error.message);
}

// Tauri's signer may store the raw Minisign text or its Base64-encoded public form.
if (!signatureText.includes('untrusted comment: signature from tauri secret key')) {
  const decodedSignature = Buffer.from(signatureText, 'base64').toString('utf8');
  if (decodedSignature.includes('untrusted comment: signature from tauri secret key')) {
    signatureText = decodedSignature;
  }
}

const publicKeyLines = Buffer.from(encodedPublicKey, 'base64').toString('utf8').trim().split(/\r?\n/);
const signatureLines = signatureText.trim().split(/\r?\n/);
const publicKeyLine = publicKeyLines.find((line) => /^R[A-Za-z0-9+/]+={0,2}$/.test(line));
const signatureLine = signatureLines.find((line) => /^R[A-Za-z0-9+/]+={0,2}$/.test(line));

if (!publicKeyLine || !signatureLine) {
  fail('could not locate the minisign public-key or signature payload line.');
}

const publicKeyBytes = Buffer.from(publicKeyLine, 'base64');
const signatureBytes = Buffer.from(signatureLine, 'base64');
if (publicKeyBytes.length !== 42 || signatureBytes.length !== 74) {
  fail('unexpected minisign payload length; refusing to publish an unverified update.');
}

// Minisign encodes the public-key and signature algorithm markers differently:
 // public keys use "Ed", while signature payloads use "ED".
if (
  publicKeyBytes.subarray(0, 2).toString('ascii') !== 'Ed' ||
  signatureBytes.subarray(0, 2).toString('ascii') !== 'ED'
) {
  fail('unexpected Minisign algorithm marker in the public key or signature.');
}

const publicKeyId = publicKeyBytes.subarray(2, 10);
const signatureKeyId = signatureBytes.subarray(2, 10);
if (!publicKeyId.equals(signatureKeyId)) {
  fail(
    'GitHub signed with a different private key than the app trusts. ' +
    'Configured public key ID: ' + publicKeyId.toString('hex') +
    '; signing key ID: ' + signatureKeyId.toString('hex') + '.'
  );
}

// Export normalized inputs so the updater's exact Minisign verifier can test them too.
try {
  writeFileSync(resolve(signaturePath + '.raw'), signatureText.endsWith('\n') ? signatureText : signatureText + '\n', 'utf8');
  writeFileSync(resolve(signaturePath + '.pub'), Buffer.from(encodedPublicKey, 'base64'));
} catch (error) {
  fail('cannot prepare normalized signature-verification inputs: ' + error.message);
}

const displayKeyId = Buffer.from(publicKeyId).reverse().toString('hex').toUpperCase();
process.stdout.write('Updater signing key matches the configured public key (key ID ' + displayKeyId + ').\n');
