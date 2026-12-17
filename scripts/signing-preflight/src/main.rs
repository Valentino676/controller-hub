use base64::{engine::general_purpose::STANDARD, Engine};
use minisign::{PublicKey, PublicKeyBox, SecretKeyBox, SignatureBox};
use minisign_verify::{PublicKey as AppPublicKey, Signature as AppSignature};
use std::{env, error::Error, fs, io::Cursor, path::Path};

fn decode_base64_key(value: &str, description: &str) -> Result<String, Box<dyn Error>> {
    let decoded = STANDARD.decode(value.trim())?;
    Ok(String::from_utf8(decoded).map_err(|error| {
        format!("{description} is not valid UTF-8: {error}")
    })?)
}

fn display_key_id(bytes: &[u8]) -> String {
    bytes
        .get(2..10)
        .unwrap_or_default()
        .iter()
        .rev()
        .map(|byte| format!("{byte:02X}"))
        .collect()
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() != 3 {
        return Err(
            "usage: controller-hub-signing-preflight <public-key.pub> <signature.sig> <signed-file>"
                .into(),
        );
    }

    let public_key_text = fs::read_to_string(Path::new(&args[0]))?;
    let signature_text = fs::read_to_string(Path::new(&args[1]))?;
    let signed_file = fs::read(Path::new(&args[2]))?;

    let private_key_b64 = env::var("TAURI_SIGNING_PRIVATE_KEY")?;
    let password = env::var("TAURI_SIGNING_PRIVATE_KEY_PASSWORD")
        .ok()
        .filter(|value| !value.is_empty());
    let private_key_text = decode_base64_key(&private_key_b64, "TAURI_SIGNING_PRIVATE_KEY")?;

    // Verify that the rotated GitHub private key matches the newly trusted app public key.
    // This run intentionally verifies a key generated without a passphrase.
    let secret_box = SecretKeyBox::from_string(&private_key_text)?;
    let secret_key = secret_box.into_secret_key(password)?;
    let derived_public_key = PublicKey::from_secret_key(&secret_key)?;

    // Parse the public key exactly as the Tauri updater does after decoding its config value.
    let configured_public_key = PublicKeyBox::from_string(&public_key_text)?.into_public_key()?;
    let derived_bytes = derived_public_key.to_bytes();
    let configured_bytes = configured_public_key.to_bytes();
    let key_id_matches = derived_bytes.get(2..10) == configured_bytes.get(2..10);
    let algorithm_matches = derived_bytes.get(..2) == configured_bytes.get(..2);
    let public_material_matches = derived_bytes.get(10..) == configured_bytes.get(10..);
    let key_pair_matches = derived_public_key == configured_public_key;

    println!("DERIVED_PUBLIC_KEY_ID={}", display_key_id(&derived_bytes));
    println!("CONFIGURED_PUBLIC_KEY_ID={}", display_key_id(&configured_bytes));
    println!("KEY_ID_MATCH={key_id_matches}");
    println!("ALGORITHM_MATCH={algorithm_matches}");
    println!("PUBLIC_KEY_MATERIAL_MATCH={public_material_matches}");
    println!("PRIVATE_PUBLIC_KEY_MATCH={key_pair_matches}");

    // Verify with the same minisign implementation used by the Tauri signer.
    let signature_box = SignatureBox::from_string(&signature_text)?;
    let signer_result = minisign::verify(
        &configured_public_key,
        &signature_box,
        Cursor::new(&signed_file),
        true,
        false,
        false,
    );
    match &signer_result {
        Ok(()) => println!("TAURI_SIGNER_LIBRARY_VERIFY=true"),
        Err(error) => println!("TAURI_SIGNER_LIBRARY_VERIFY=false: {error}"),
    }

    // Verify with the exact minisign-verify implementation used by the installed app.
    let app_public_key = AppPublicKey::decode(&public_key_text)?;
    let app_signature = AppSignature::decode(&signature_text)?;
    let app_result = app_public_key.verify(&signed_file, &app_signature, true);
    match &app_result {
        Ok(()) => println!("APP_UPDATER_VERIFY=true"),
        Err(error) => println!("APP_UPDATER_VERIFY=false: {error}"),
    }

    if !key_pair_matches {
        return Err("The GitHub private key does not derive the public key embedded in Controller Hub.".into());
    }
    signer_result?;
    app_result?;
    println!("SIGNATURE_PREFLIGHT_OK");
    Ok(())
}
