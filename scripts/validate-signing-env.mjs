const required = [
  'TAURI_SIGNING_PRIVATE_KEY',
  'TAURI_SIGNING_PRIVATE_KEY_PASSWORD',
];
const missing = required.filter((name) => !process.env[name]?.trim());
if (missing.length > 0) {
  console.error('validate-signing-env: required GitHub Actions secret(s) missing: ' + missing.join(', ') + '.');
  process.exit(1);
}
process.stdout.write('Updater signing secrets are present.\n');
