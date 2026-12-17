const privateKey = process.env.TAURI_SIGNING_PRIVATE_KEY?.trim();
const password = process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD;

if (!privateKey) {
  console.error('validate-signing-env: TAURI_SIGNING_PRIVATE_KEY is missing.');
  process.exit(1);
}

if (!password) {
  console.error('validate-signing-env: TAURI_SIGNING_PRIVATE_KEY_PASSWORD is missing.');
  process.exit(1);
}

process.stdout.write('Updater private signing key and password are present.\\n');
