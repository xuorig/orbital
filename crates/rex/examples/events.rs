//! Attaches to the session that holds this terminal and prints its events
//! for a while. Run it in a Rex terminal, which sets REX_BLOCK.
//!
//!     cargo run -p rex --example events -- 30

use std::time::{Duration, Instant};

use rex::{Client, ClientInfo};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let seconds: u64 = match std::env::args().nth(1) {
        Some(arg) => arg.parse()?,
        None => 30,
    };
    let block = std::env::var("REX_BLOCK").map_err(|_| "REX_BLOCK is not set")?;

    let mut client = Client::connect(ClientInfo::new("rex-example", "0.1.0"))?;
    let session_id = client.attach_to_block(&block)?;
    println!("attached to {session_id}, listening for {seconds}s");

    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let Some(event) = client.next_event(remaining)? else {
            return Ok(());
        };
        match event.in_session() {
            Some((_, name, fields)) => println!("{:>4}  {name}  {fields}", event.seq),
            None => println!("{:>4}  {}  {}", event.seq, event.name, event.payload),
        }
    }
}
