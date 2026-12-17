const privateKey = process.env.TAURI_SIGNING_PRIVATE_KEY?.trim();

if (!privateKey) {
  console.error('validate-signing-env: TAURI_SIGNING_PRIVATE_KEY is missing.');
  process.exit(1);
}

// Tauri supports keys without a passphrase. In that case the password
// environment variable is intentionally omitted from the build workflow.
process.stdout.write('Updater private signing key is present.\n');
