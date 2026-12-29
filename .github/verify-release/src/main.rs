//! Verify the exact bytes, package names and version before publishing a draft.
use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use std::{env, error::Error, fs, path::Path};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn decode(encoded: &str) -> Result<String> {
    Ok(String::from_utf8(STANDARD.decode(encoded.trim())?)?)
}

fn matches(comment: &str, file: &str, version: &str) -> bool {
    let field = |prefix: &str, expected: &str| {
        comment
            .split('\t')
            .filter_map(|part| part.strip_prefix(prefix))
            .eq([expected])
    };
    field("file:", file) && field("version:", version)
}

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let dir = args.next().ok_or("Missing asset directory")?;
    let version = args.next().ok_or("Missing release version")?;
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../../../src-tauri/tauri.conf.json"))?;
    let key = PublicKey::decode(&decode(
        config["plugins"]["updater"]["pubkey"]
            .as_str()
            .ok_or("Missing updater key")?,
    )?)?;
    let mut packages = 0;
    for name in args {
        let path = Path::new(&dir).join(&name);
        let signature = Signature::decode(&decode(&fs::read_to_string(
            Path::new(&dir).join(format!("{name}.sig")),
        )?)?)?;
        key.verify(&fs::read(path)?, &signature, true)?;
        if !matches(signature.trusted_comment(), &name, &version) {
            return Err(format!("Invalid signed metadata for {name} {version}").into());
        }
        println!("Verified {name} {version}");
        packages += 1;
    }
    if packages == 0 {
        return Err("No packages supplied".into());
    }
    Ok(())
}

#[test]
fn require_exact_unambiguous_signed_metadata() {
    let comment = "timestamp:1\tfile:app.zip\tversion:1.0.0";
    assert!(matches(comment, "app.zip", "1.0.0"));
    assert!(!matches(comment, "app.zip", "1.0"));
    assert!(!matches(comment, "other.zip", "1.0.0"));
    assert!(!matches(
        &format!("{comment}\tversion:2"),
        "app.zip",
        "1.0.0"
    ));
}
