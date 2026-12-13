use std::path::PathBuf;

fn main() {
    let lock = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("wetype.lock");
    println!("cargo:rerun-if-changed={}", lock.display());

    let text = std::fs::read_to_string(&lock).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
    let version = parsed
        .get("version")
        .and_then(serde_json::Value::as_str)
        .unwrap();

    println!("cargo:rustc-env=WETYPE_APP_VERSION={version}");
}
