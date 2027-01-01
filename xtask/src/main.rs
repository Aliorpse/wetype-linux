//! Workspace maintenance and cross-target development CLI.
//!
//! Invoked via `cargo xtask <subcommand>` (`.cargo/config.toml`):
//! - `cargo xtask lint [cargo-clippy-args...]`
//! - `cargo xtask test [cargo-test-args...]`
//! - `cargo xtask install-wetype [--force] [dest-dir]`
//! - `cargo xtask update-wetype`

mod dev;
mod wetype;

use std::env;
use std::path::PathBuf;

use anyhow::{Result, bail};

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let Some(cmd) = args.next() else {
        print_usage();
        bail!("missing subcommand");
    };

    let root = workspace_root();
    match cmd.as_str() {
        "lint" => {
            let extra: Vec<String> = args.collect();
            dev::lint(&root, &extra)
        }
        "test" => {
            let extra: Vec<String> = args.collect();
            dev::test(&root, &extra)
        }
        "install-wetype" => wetype::install(&root, args),
        "update-wetype" => wetype::update(&root, args),
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        other => {
            print_usage();
            bail!("unknown subcommand `{other}`");
        }
    }
}

fn print_usage() {
    eprintln!(
        "Usage:\n  \
         cargo xtask lint [args...]\n  \
         cargo xtask test [args...]\n  \
         cargo xtask install-wetype [--force] [dest-dir]\n  \
         cargo xtask update-wetype"
    );
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask must live directly under workspace root")
        .to_path_buf()
}
