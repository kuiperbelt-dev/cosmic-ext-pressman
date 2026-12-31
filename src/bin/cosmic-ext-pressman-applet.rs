#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

#[macro_use]
#[path = "../say.rs"]
mod say;

const USAGE: &str = "usage: cosmic-ext-pressman-applet [--version | --help]";

fn main() -> cosmic::iced::Result {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let program = "cosmic-ext-pressman-applet";
    let version = env!("CARGO_PKG_VERSION");
    if args.is_empty() {
        cosmic_ext_log::start(program, version);
    } else {
        cosmic_ext_log::start_quietly(program, version);
    }
    match args.first().and_then(|a| a.to_str()) {
        _ if args.is_empty() => {
            cosmic_ext_pressman::carry::run();
            cosmic_ext_pressman::applet::run()
        }
        Some("--version" | "-V") if args.len() == 1 => {
            answer!("cosmic-ext-pressman-applet {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("--help" | "-h") if args.len() == 1 => {
            answer!("{USAGE}");
            Ok(())
        }
        _ => {
            say!("{USAGE}");
            std::process::exit(2);
        }
    }
}
