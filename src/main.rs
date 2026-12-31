#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

#[macro_use]
mod say;

use cosmic_ext_pressman::ui::{App, Flags};
use cosmic_ext_pressman::{carry, envelope, fl, settings::Settings};
use pressman_core::{Bus, Client, Journal};

const USAGE: &str = "usage: cosmic-ext-pressman [--printer NAME]
       cosmic-ext-pressman --envelope [--printer NAME]
       cosmic-ext-pressman --version | --help";

fn main() {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let program = "cosmic-ext-pressman";
    let version = env!("CARGO_PKG_VERSION");
    if matches!(
        args.first().map(String::as_str),
        Some("--version" | "-V" | "--help" | "-h")
    ) {
        cosmic_ext_log::start_quietly(program, version);
    } else {
        cosmic_ext_log::start(program, version);
    }
    let envelope = args.iter().any(|a| a == "--envelope");
    let args: Vec<String> = args.into_iter().filter(|a| a != "--envelope").collect();
    let printer = match args.as_slice() {
        [] => None,
        [flag, name] if flag == "--printer" => Some(name.clone()),
        [flag] if flag == "--version" || flag == "-V" => {
            answer!("cosmic-ext-pressman {}", env!("CARGO_PKG_VERSION"));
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
    carry::run();
    fl::init();
    let client = Client::from_env();
    cosmic_ext_log::debug!("server", "The print server is {}", client.server().reach());
    if envelope {
        let Some(folder) = Settings::folder() else {
            cosmic_ext_log::error!("no-home", "No home folder for the app's own files");
            std::process::exit(1);
        };
        let flags = envelope::Flags {
            client,
            folder,
            printer,
        };
        if envelope::run(flags).is_err() {
            cosmic_ext_log::error!("window-failed", "The window stopped with an error");
            std::process::exit(1);
        }
        return;
    }
    let (Some(journal), Some(settings)) = (Journal::for_user(), Settings::folder()) else {
        cosmic_ext_log::error!("no-home", "No home folder for the app's own files");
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
                .min_width(440.0)
                .min_height(360.0),
        );
    if cosmic::app::run_single_instance::<App>(settings, flags).is_err() {
        cosmic_ext_log::error!("window-failed", "The window stopped with an error");
        std::process::exit(1);
    }
}
