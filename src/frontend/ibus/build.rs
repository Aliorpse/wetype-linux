use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");

    let output = Command::new("pkg-config")
        .args(["--libs", "ibus-1.0"])
        .output()
        .expect("failed to execute `pkg-config --libs ibus-1.0`");

    assert!(
        output.status.success(),
        "`pkg-config --libs ibus-1.0` failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );

    let flags = String::from_utf8(output.stdout).expect("pkg-config output is not valid UTF-8");
    for token in flags.split_whitespace() {
        if let Some(lib) = token.strip_prefix("-l") {
            println!("cargo:rustc-link-lib={lib}");
        } else if let Some(dir) = token.strip_prefix("-L") {
            println!("cargo:rustc-link-search=native={dir}");
        }
    }
}
