//! The npm package, whose launcher starts the program that its install script
//! downloads.
#![cfg(unix)]

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// A copy of the package with another install script
fn package(install: &str) -> tempfile::TempDir {
    let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("npm/bin/i18n-convert");
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("bin")).unwrap();
    std::fs::copy(launcher, dir.path().join("bin/i18n-convert")).unwrap();
    std::fs::write(dir.path().join("install.js"), install).unwrap();
    dir
}

fn launch(package: &tempfile::TempDir) -> Output {
    let mut child = Command::new("node")
        .arg("bin/i18n-convert")
        .args(["a b", "--to"])
        .current_dir(package.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .expect("this test needs Node");
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(10) {
            // With all that it has started
            let group = format!("-{}", child.id());
            Command::new("kill").args(["-9", &group]).status().unwrap();
            panic!("the launcher does not end");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    child.wait_with_output().unwrap()
}

#[test]
fn the_launcher_gets_the_program_if_no_install_script_ran() {
    // pnpm runs none unless it is told to.
    let package = package(
        r##"
        const fs = require("fs");
        console.log("Downloading");
        const program = "#!/bin/sh\nfor word in \"$@\"; do echo \"[$word]\"; done\nexit 3\n";
        fs.mkdirSync(__dirname + "/program");
        fs.writeFileSync(__dirname + "/program/i18n-convert", program, { mode: 0o755 });
        "##,
    );
    for downloads in [true, false] {
        let output = launch(&package);
        // Nothing but the output of the program, for `> file`.
        assert_eq!(String::from_utf8_lossy(&output.stdout), "[a b]\n[--to]\n");
        assert_eq!(output.status.code(), Some(3));
        let told = String::from_utf8_lossy(&output.stderr);
        assert_eq!(told.contains("Downloading"), downloads, "{told}");
    }
}

#[test]
fn a_failed_download_ends_the_launcher() {
    let output = launch(&package("console.error('no network'); process.exit(1);"));
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("no network"));
}
