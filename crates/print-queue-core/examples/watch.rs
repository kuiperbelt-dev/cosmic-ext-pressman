//! Watches the server in `CUPS_SERVER` and prints a line per change, without names or titles.
//! For trying the watcher against a rig: `eval "$(tools/cups-rig.sh env DIR)"` first.

use std::time::{SystemTime, UNIX_EPOCH};

use print_queue_core::{Bus, Client, Timing, Update, Watcher};

fn main() {
    if std::env::var_os("CUPS_SERVER").is_none() {
        eprintln!("CUPS_SERVER is not set; this example does not pick a server by itself");
        std::process::exit(2);
    }
    let bus = match std::env::var("DBUS_SYSTEM_BUS_ADDRESS") {
        Ok(address) => Bus::Address(address),
        Err(_) => Bus::Off,
    };
    let client = Client::from_env();
    println!("{} server {}", now(), client.server());
    let _watcher = Watcher::start(client, bus, Timing::default(), |update| match update {
        Update::Now(s) => {
            println!(
                "{} {} printers, {} jobs",
                now(),
                s.printers.len(),
                s.jobs.len()
            );
        }
        Update::Lost(e) => println!("{} {e}", now()),
    });
    loop {
        std::thread::park();
    }
}

fn now() -> String {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}.{:03}", since.as_secs(), since.subsec_millis())
}
