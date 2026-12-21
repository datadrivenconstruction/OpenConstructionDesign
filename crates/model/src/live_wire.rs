// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Transports of a live peer: WebSocket (`ws://`, `wss://` with TLS), the relay's default and
//! the only one a browser has, and newline-delimited TCP (`tcp://host:port`, LAN option).
//! Both hand incoming frames to a channel and take outgoing ones through `Wire::send`.

use std::sync::mpsc::Receiver;

#[cfg(not(target_arch = "wasm32"))]
pub use native::open;
#[cfg(target_arch = "wasm32")]
pub use web::open;

/// The sending half of a connection.
#[cfg(not(target_arch = "wasm32"))]
pub type Out = Box<dyn Wire + Send>;
#[cfg(target_arch = "wasm32")]
pub type Out = Box<dyn Wire>;

pub trait Wire {
    fn send(&mut self, frame: &str) -> Result<(), String>;
}

/// True when a token sent to `url` would cross the network unencrypted.
pub fn insecure(url: &str) -> bool {
    let (scheme, rest) = url.split_once("://").unwrap_or(("tcp", url));
    if scheme.eq_ignore_ascii_case("wss") {
        return false;
    }
    let host = rest.split(['/', '?']).next().unwrap_or("");
    let host = match host.strip_prefix('[') {
        Some(h) => h.split(']').next().unwrap_or(""),
        None => host.rsplit_once(':').map_or(host, |(h, _)| h),
    };
    !matches!(host.to_ascii_lowercase().as_str(), "localhost" | "127.0.0.1" | "::1")
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::io::{BufRead, BufReader, ErrorKind, Write};
    use std::net::{TcpStream, ToSocketAddrs};
    use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
    use std::thread;
    use std::time::Duration;

    use super::{Out, Wire};

    /// How long a socket read waits before queued outgoing frames are written.
    const POLL: Duration = Duration::from_millis(20);

    struct Tcp(TcpStream);

    impl Wire for Tcp {
        fn send(&mut self, frame: &str) -> Result<(), String> {
            let mut l = frame.to_string();
            l.push('\n');
            self.0.write_all(l.as_bytes()).map_err(|e| e.to_string())
        }
    }

    struct Ws(Sender<String>);

    impl Wire for Ws {
        fn send(&mut self, frame: &str) -> Result<(), String> {
            self.0.send(frame.to_string()).map_err(|_| "connection closed".to_string())
        }
    }

    /// Opens `url` and returns the sending half and the incoming frames.
    pub fn open(url: &str) -> Result<(Out, Receiver<String>), String> {
        let lower = url.to_ascii_lowercase();
        if lower.starts_with("ws://") || lower.starts_with("wss://") {
            return open_ws(url);
        }
        let addr = url.strip_prefix("tcp://").unwrap_or(url);
        let a = addr
            .to_socket_addrs()
            .map_err(|e| e.to_string())?
            .next()
            .ok_or_else(|| format!("{addr}: no address"))?;
        let s = TcpStream::connect(a).map_err(|e| e.to_string())?;
        let inp = s.try_clone().map_err(|e| e.to_string())?;
        let (tx, rx) = channel();
        thread::spawn(move || {
            for line in BufReader::new(inp).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Ok((Box::new(Tcp(s)), rx))
    }

    fn open_ws(url: &str) -> Result<(Out, Receiver<String>), String> {
        use tungstenite::stream::MaybeTlsStream;
        use tungstenite::{Error, Message};
        let (mut ws, _) = tungstenite::connect(url).map_err(|e| e.to_string())?;
        let timed = match ws.get_mut() {
            MaybeTlsStream::Plain(s) => s.set_read_timeout(Some(POLL)),
            MaybeTlsStream::NativeTls(s) => s.get_mut().set_read_timeout(Some(POLL)),
            _ => Ok(()),
        };
        timed.map_err(|e| e.to_string())?;
        let (in_tx, in_rx) = channel::<String>();
        let (out_tx, out_rx) = channel::<String>();
        thread::spawn(move || 'conn: loop {
            loop {
                match out_rx.try_recv() {
                    Ok(f) => {
                        if ws.send(Message::text(f)).is_err() {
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
                    if in_tx.send(t.to_owned()).is_err() {
                        break;
                    }
                }
                Ok(Message::Close(_)) => break,
                Ok(_) => {}
                Err(Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(_) => break,
            }
        });
        Ok((Box::new(Ws(out_tx)), in_rx))
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::mpsc::{channel, Receiver};

    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::JsCast;
    use web_sys::{MessageEvent, WebSocket};

    use super::{Out, Wire};

    /// The page's WebSocket; frames written before it opens wait in `queue`.
    struct Ws {
        ws: WebSocket,
        queue: Rc<RefCell<Vec<String>>>,
    }

    impl Wire for Ws {
        fn send(&mut self, frame: &str) -> Result<(), String> {
            match self.ws.ready_state() {
                WebSocket::CONNECTING => {
                    self.queue.borrow_mut().push(frame.to_string());
                    Ok(())
                }
                WebSocket::OPEN => self.ws.send_with_str(frame).map_err(|e| format!("{e:?}")),
                _ => Err("connection closed".into()),
            }
        }
    }

    pub fn open(url: &str) -> Result<(Out, Receiver<String>), String> {
        let lower = url.to_ascii_lowercase();
        if !(lower.starts_with("ws://") || lower.starts_with("wss://")) {
            return Err(format!("{url}: the browser connects only to ws:// or wss://"));
        }
        let ws = WebSocket::new(url).map_err(|e| format!("{e:?}"))?;
        let (tx, rx) = channel::<String>();
        let on_msg = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
            if let Some(t) = e.data().as_string() {
                let _ = tx.send(t);
            }
        });
        ws.set_onmessage(Some(on_msg.as_ref().unchecked_ref()));
        on_msg.forget();
        let queue = Rc::new(RefCell::new(Vec::<String>::new()));
        let (q, w) = (queue.clone(), ws.clone());
        let on_open = Closure::<dyn FnMut()>::new(move || {
            for f in q.borrow_mut().drain(..) {
                let _ = w.send_with_str(&f);
            }
        });
        ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
        on_open.forget();
        Ok((Box::new(Ws { ws, queue }), rx))
    }
}

#[cfg(test)]
mod tests {
    use super::insecure;

    #[test]
    fn tokens_cross_the_network_in_clear_only_without_tls_off_this_machine() {
        assert!(!insecure("wss://relay.example.org"));
        assert!(!insecure("ws://localhost:8790"));
        assert!(!insecure("ws://127.0.0.1:8790/"));
        assert!(!insecure("ws://[::1]:8790"));
        assert!(!insecure("127.0.0.1:8791"));
        assert!(insecure("ws://relay.example.org:8790"));
        assert!(insecure("tcp://10.0.0.5:8791"));
        assert!(insecure("192.168.1.20:8791"));
    }
}
