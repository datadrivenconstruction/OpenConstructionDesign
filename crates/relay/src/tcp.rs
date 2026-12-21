// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Newline-delimited frames over TCP, one thread per connection.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::thread;

use crate::{session, Hub, Tokens};

/// Serves newline-delimited frames on `bind` (LAN, tests; TLS via a stream proxy). Returns the
/// bound address; `hub` may be shared with a WebSocket listener.
pub fn serve_tcp(bind: &str, hub: Arc<Mutex<Hub>>, tokens: Arc<Tokens>) -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind(bind)?;
    let addr = listener.local_addr()?;
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (hub, tokens) = (hub.clone(), tokens.clone());
            thread::spawn(move || tcp_conn(stream, &hub, &tokens));
        }
    });
    Ok(addr)
}

fn tcp_conn(stream: TcpStream, hub: &Mutex<Hub>, tokens: &Tokens) {
    let Ok(mut w) = stream.try_clone() else { return };
    let (tx, rx) = channel::<String>();
    thread::spawn(move || {
        for mut l in rx {
            l.push('\n');
            if w.write_all(l.as_bytes()).is_err() {
                break;
            }
        }
        let _ = w.shutdown(std::net::Shutdown::Both);
    });
    let frames = BufReader::new(stream).lines().map_while(Result::ok);
    session(frames, tx, hub, tokens);
}
