use minisign_verify::{PublicKey, Signature};
use std::{env, error::Error, fs, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() != 3 {
        return Err("usage: verify-updater-signature <public-key.pub> <signature.sig> <signed-file>".into());
    }

    let public_key = PublicKey::from_file(Path::new(&args[0]))?;
    let signature = Signature::from_file(Path::new(&args[1]))?;
    let signed_file = fs::read(&args[2])?;

    public_key.verify(&signed_file, &signature, true)?;

    println!("The updater signature passes the same minisign-verify crate used by tauri-plugin-updater.");
    Ok(())
}
