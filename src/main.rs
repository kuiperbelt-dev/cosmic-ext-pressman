#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

#[macro_use]
mod say;

use cosmic_ext_print_queue::ui::{App, Flags};
use cosmic_ext_print_queue::{clock, fl, settings::Settings};
use print_queue_core::{Bus, Client, Journal};

const USAGE: &str = "usage: cosmic-ext-print-queue [--printer NAME]
       cosmic-ext-print-queue --version | --help";

fn main() {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let printer = match args.as_slice() {
        [] => None,
        [flag, name] if flag == "--printer" => Some(name.clone()),
        [flag] if flag == "--version" || flag == "-V" => {
            answer!("cosmic-ext-print-queue {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        [flag] if flag == "--help" || flag == "-h" => {
            answer!("{USAGE}");
            return;
        }
        _ => {
            say!("{USAGE}");
            std::process::exit(2);
        }
    };
    fl::init();
    let client = Client::from_env();
    say!("{} print server {}", clock(), client.server());
    let (Some(journal), Some(settings)) = (Journal::for_user(), Settings::folder()) else {
        say!("{} no home folder for the app's own files", clock());
        std::process::exit(1);
    };
    let flags = Flags {
        client,
        journal,
        bus: Bus::System,
        settings,
        printer,
    };
    let settings = cosmic::app::Settings::default()
        .size(cosmic::iced::Size::new(920.0, 600.0))
        .size_limits(
            cosmic::iced::Limits::NONE
                .min_width(560.0)
                .min_height(360.0),
        );
    if let Err(e) = cosmic::app::run_single_instance::<App>(settings, flags) {
        say!("{} the window stopped: {e}", clock());
        std::process::exit(1);
    }
}
