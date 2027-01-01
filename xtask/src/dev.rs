//! Unified cross-target workspace commands (`lint`, `test`).

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, ensure};

const LINUX_PACKAGES: &[&str] = &[
    "wetype-common",
    "wetype-frontend-common",
    "wetype-frontend-ibus",
    "xtask",
];
const BACKEND_PACKAGE: &str = "wetype-backend";
const WINDOWS_TARGET: &str = "x86_64-pc-windows-gnu";

pub fn lint(root: &Path, extra: &[String]) -> Result<()> {
    run_cargo(root, &["fmt", "--check"], &[], &[], &[])?;

    let mut linux = vec!["clippy"];
    push_linux_packages(&mut linux);
    linux.push("--all-targets");
    run_cargo(root, &linux, extra, &["--", "-D", "warnings"], &[])?;

    run_cargo(
        root,
        &[
            "clippy",
            "-p",
            BACKEND_PACKAGE,
            "--target",
            WINDOWS_TARGET,
            "--all-targets",
        ],
        extra,
        &["--", "-D", "warnings"],
        &[],
    )
}

pub fn test(root: &Path, extra: &[String]) -> Result<()> {
    let mut linux = vec!["test"];
    push_linux_packages(&mut linux);
    run_cargo(root, &linux, extra, &[], &[])?;

    // Isolate backend Wine tests from `$HOME/.wine` and suppress Mono/Gecko prompts.
    let mut wine_env: Vec<(&str, OsString)> = vec![
        ("WINEARCH", "win64".into()),
        ("WINEDLLOVERRIDES", "mscoree,mshtml=".into()),
    ];
    if env::var_os("WINEPREFIX").is_none_or(|v| v.is_empty()) {
        let target_dir = env::var_os("CARGO_TARGET_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("target"));
        let prefix = target_dir.join("wine-test-prefix");
        fs::create_dir_all(&prefix)
            .with_context(|| format!("failed to create Wine test prefix {}", prefix.display()))?;
        wine_env.push(("WINEPREFIX", prefix.into_os_string()));
    }

    run_cargo(
        root,
        &["test", "-p", BACKEND_PACKAGE, "--target", WINDOWS_TARGET],
        extra,
        &[],
        &wine_env,
    )
}

fn push_linux_packages(args: &mut Vec<&'static str>) {
    for pkg in LINUX_PACKAGES {
        args.push("-p");
        args.push(pkg);
    }
}

fn run_cargo(
    root: &Path,
    head: &[&str],
    extra: &[String],
    tail: &[&str],
    envs: &[(&str, OsString)],
) -> Result<()> {
    let cargo: OsString = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(&cargo);
    cmd.current_dir(root).args(head).args(extra).args(tail);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let status = cmd
        .status()
        .with_context(|| format!("failed to spawn cargo {}", head.join(" ")))?;
    ensure!(
        status.success(),
        "cargo {} failed ({status})",
        head.join(" ")
    );
    Ok(())
}
