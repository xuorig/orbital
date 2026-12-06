//! Connects to the Rex server and prints its version.
//!
//!     cargo run -p rex --example version

use rex::{Client, ClientInfo};
use serde_json::Value;

fn main() -> Result<(), rex::Error> {
    let mut client = Client::connect(ClientInfo::new("rex-example", "0.1.0"))?;
    let version = client.call("server.version", Value::Null)?;
    println!("API revision {}", client.api_revision());
    println!("{version:#}");
    Ok(())
}
