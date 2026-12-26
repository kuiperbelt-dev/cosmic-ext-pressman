//! The options that print and end, which need no desktop and no print server.

use std::process::{Command, Output};

fn run(program: &str, arg: &str) -> Output {
    Command::new(program)
        .arg(arg)
        .env_clear()
        .output()
        .expect("the program runs")
}

#[test]
fn version_and_help_need_no_desktop() {
    let programs = [
        (
            env!("CARGO_BIN_EXE_cosmic-ext-print-queue"),
            "cosmic-ext-print-queue",
        ),
        (
            env!("CARGO_BIN_EXE_cosmic-ext-print-queue-applet"),
            "cosmic-ext-print-queue-applet",
        ),
    ];
    for (program, name) in programs {
        let version = run(program, "--version");
        assert!(version.status.success());
        assert_eq!(
            String::from_utf8_lossy(&version.stdout),
            format!("{name} 0.1.0\n")
        );
        let help = run(program, "--help");
        assert!(help.status.success());
        assert!(String::from_utf8_lossy(&help.stdout).starts_with("usage: "));
        assert_eq!(run(program, "--nonsense").status.code(), Some(2));
    }
}
