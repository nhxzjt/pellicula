//! Test helper for the confinement tests: tries one forbidden thing and says
//! what happened. `probe read FILE`, `probe write FILE`,
//! `probe connect ADDRESS`, `probe spawn PROGRAM` or `probe alive`.

use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let what = args.iter().map(String::as_str).collect::<Vec<_>>();
    let said = match what.as_slice() {
        ["alive"] => "alive".to_owned(),
        ["read", path] => match std::fs::read(path) {
            Ok(bytes) => format!("read {} bytes", bytes.len()),
            Err(e) => format!("read failed {e}"),
        },
        ["write", path] => match std::fs::OpenOptions::new().write(true).open(path) {
            Ok(mut file) => match file.write_all(b"changed") {
                Ok(()) => "write done".to_owned(),
                Err(e) => format!("write failed {e}"),
            },
            Err(e) => format!("write failed {e}"),
        },
        ["create", path] => match std::fs::write(path, b"changed") {
            Ok(()) => "write done".to_owned(),
            Err(e) => format!("write failed {e}"),
        },
        ["connect", address] => match address.parse::<SocketAddr>() {
            Ok(address) => match TcpStream::connect_timeout(&address, Duration::from_secs(3)) {
                Ok(_) => "connected".to_owned(),
                Err(e) => format!("connect failed {e}"),
            },
            Err(e) => format!("bad address {e}"),
        },
        ["spawn", program] => {
            let run = std::process::Command::new(program)
                .arg("/?")
                .stdin(std::process::Stdio::piped())
                .output();
            match run {
                Ok(_) => "started another program".to_owned(),
                Err(e) => format!("spawn failed {e}"),
            }
        }
        _ => "unknown request".to_owned(),
    };
    let _ = writeln!(std::io::stdout(), "{said}");
}
