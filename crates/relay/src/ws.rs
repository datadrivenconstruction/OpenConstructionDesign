// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! WebSocket listener: one text message per frame. Plain `ws://`; TLS terminates at the proxy.

use std::io::ErrorKind;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{channel, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use tungstenite::{Error, Message};

use crate::{session, Hub, Tokens};

/// How long a socket read waits before outgoing frames are flushed.
const POLL: Duration = Duration::from_millis(20);

pub fn serve_ws(bind: &str, hub: Arc<Mutex<Hub>>, tokens: Arc<Tokens>) -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind(bind)?;
    let addr = listener.local_addr()?;
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (hub, tokens) = (hub.clone(), tokens.clone());
            thread::spawn(move || ws_conn(stream, hub, tokens));
        }
    });
    Ok(addr)
}

fn ws_conn(stream: TcpStream, hub: Arc<Mutex<Hub>>, tokens: Arc<Tokens>) {
    let Ok(mut ws) = tungstenite::accept(stream) else { return };
    if ws.get_ref().set_read_timeout(Some(POLL)).is_err() {
        return;
    }
    let (in_tx, in_rx) = channel::<String>();
    let (out_tx, out_rx) = channel::<String>();
    let s = thread::spawn(move || session(in_rx.into_iter(), out_tx, &hub, &tokens));
    'conn: loop {
        // the session ends (out_rx disconnects) on a bad hello or after the peer left
        loop {
            match out_rx.try_recv() {
                Ok(l) => {
                    if ws.send(Message::text(l)).is_err() {
                        break 'conn;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let _ = ws.close(None);
                    let _ = ws.flush();
                    break 'conn;
                }
            }
        }
        match ws.read() {
            Ok(m @ Message::Text(_)) => {
                let Ok(t) = m.to_text() else { continue };
                if t.is_empty() && in_tx.send(t.to_owned()).is_err() {
                    continue;
                }
            }
            Ok(Message::Close(_)) => break,
            Ok(_) => {}
            Err(Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
    }
    drop(in_tx);
    let _ = s.join();
}
