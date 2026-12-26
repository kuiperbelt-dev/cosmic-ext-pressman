//! tools/run-in-rig.sh starts nothing unless a rig stands behind it. A made-up virtual desktop
//! lets everything else it asks for succeed, so that only the rig's absence can stop it.

use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::{Command, Output};

const SCRIPT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/run-in-rig.sh");

/// Runs the script with `args`, then `-- touch <folder>/started`.
fn run(folder: &Path, args: &[&str]) -> Output {
    Command::new(SCRIPT)
        .args(args)
        .args(["--", "touch"])
        .arg(folder.join("started"))
        .env_remove("CUPS_SERVER")
        .env("XDG_RUNTIME_DIR", folder)
        .env("VDESK_NAME", "made-up")
        .output()
        .expect("the script runs")
}

fn refused(folder: &Path, args: &[&str]) {
    let out = run(folder, args);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{args:?} was accepted");
    assert!(said.contains("refused:"), "{args:?}: {said}");
    assert!(
        !folder.join("started").exists(),
        "{args:?} started the program"
    );
}

#[test]
fn nothing_starts_without_a_rig() {
    let folder = tempfile::tempdir().unwrap();
    let desk = folder.path().join("vdesk-made-up");
    std::fs::create_dir(&desk).unwrap();
    std::fs::write(
        desk.join("env"),
        "WAYLAND_DISPLAY=made-up-display\nDBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent\n",
    )
    .unwrap();
    let _display = UnixListener::bind(folder.path().join("made-up-display")).unwrap();

    refused(folder.path(), &[]);
    let plain = folder.path().join("plain");
    std::fs::create_dir(&plain).unwrap();
    let plain = plain.to_str().unwrap();
    refused(folder.path(), &["--use", plain]);
    // A socket that looks like a server's, without a rig's marker.
    let _server = UnixListener::bind(Path::new(plain).join("cups.sock")).unwrap();
    refused(folder.path(), &["--use", plain]);
    refused(folder.path(), &["--use", "/run/cups"]);
    // A rig that could not be started.
    refused(folder.path(), &[plain, "--no-such-option"]);
}
