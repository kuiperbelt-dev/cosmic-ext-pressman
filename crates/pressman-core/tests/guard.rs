//! The rig refuses every server but its own. Nothing here talks to any server.

use std::os::unix::fs::symlink;
use std::process::Command;

const RIG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/cups-rig.sh");

/// Why the guard refused `server`, or `None` if it accepted it.
fn refusal(server: Option<&str>) -> Option<String> {
    let mut guard = Command::new(RIG);
    guard.arg("guard").env_remove("CUPS_SERVER");
    if let Some(server) = server {
        guard.env("CUPS_SERVER", server);
    }
    let out = guard.output().expect("the rig script runs");
    if out.status.success() {
        return None;
    }
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(said.contains("refused:"), "{said}");
    Some(said)
}

fn accepted(server: &str) -> bool {
    refusal(Some(server)).is_none()
}

#[test]
fn only_a_rig_socket_is_accepted() {
    let folder = tempfile::tempdir().unwrap();
    let inside = |name: &str| folder.path().join(name).display().to_string();
    // The system's socket is named as such, so that no marker could ever let it through.
    for system in [
        "/run/cups/cups.sock",
        "/var/run/cups/cups.sock",
        "/run/cups/../cups/cups.sock",
    ] {
        assert!(
            refusal(Some(system))
                .expect(system)
                .contains("the system's")
        );
    }
    for network in [
        "localhost:631",
        "localhost",
        "127.0.0.1:631",
        "[::1]:631",
        "localhost:8631",
    ] {
        assert!(!accepted(network), "{network} was accepted");
    }
    for unset in [None, Some("")] {
        assert!(refusal(unset).expect("unset").contains("not set"));
    }
    // A socket that is not marked as a rig's.
    assert!(!accepted(&inside("cups.sock")));

    std::fs::write(inside("rig.marker"), "test").unwrap();
    assert!(accepted(&inside("cups.sock")));
    assert!(!accepted(&inside("other.sock")));

    // A link in a rig's folder that leads to the system's socket.
    symlink("/run/cups/cups.sock", inside("cups.sock")).unwrap();
    assert!(!accepted(&inside("cups.sock")));
}
