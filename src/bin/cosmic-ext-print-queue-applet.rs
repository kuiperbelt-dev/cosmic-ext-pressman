#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

#[macro_use]
#[path = "../say.rs"]
mod say;

const USAGE: &str = "usage: cosmic-ext-print-queue-applet [--version | --help]";

fn main() -> cosmic::iced::Result {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.first().and_then(|a| a.to_str()) {
        _ if args.is_empty() => cosmic_ext_print_queue::applet::run(),
        Some("--version" | "-V") if args.len() == 1 => {
            answer!(
                "cosmic-ext-print-queue-applet {}",
                env!("CARGO_PKG_VERSION")
            );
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
