//! For scripts that check a rig: the printers and jobs of the server named by `CUPS_SERVER`,
//! one a line. It runs for no other server.

use print_queue_core::{Client, Server, Which};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let server = std::env::var("CUPS_SERVER")?;
    if !server.starts_with("/tmp/") {
        return Err("CUPS_SERVER is not a rig's socket".into());
    }
    let client = Client::new(Server::parse(&server));
    for p in client.printers()? {
        println!("printer {} {:?}", p.name, p.state);
    }
    let finished = client.jobs(Which::Finished)?;
    for j in client.jobs(Which::Queue)?.iter().chain(&finished) {
        println!("job {} {:?}", j.id, j.state);
    }
    Ok(())
}
