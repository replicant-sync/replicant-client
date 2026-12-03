//! Runs the connection over the host's `replicant_ws` imports. Their `receive` blocks, so it has a
//! thread of its own. A browser sets the User-Agent itself, and reports a refused upgrade only as
//! a failed connection, so `Refused` is never sent.

use tokio::sync::{mpsc, oneshot};

use super::{Outgoing, SocketEvent};

const FIRST_BUFFER: usize = 64 * 1024;

#[link(wasm_import_module = "replicant_ws")]
extern "C" {
    /// A handle above 0, or -1.
    #[link_name = "open"]
    fn ws_open(url: *const u8, len: i32) -> i32;
    /// 0, or -1.
    #[link_name = "send"]
    fn ws_send(handle: i32, data: *const u8, len: i32) -> i32;
    /// The message's length, -1 closed, -2 the buffer is too small (the message is kept).
    #[link_name = "receive"]
    fn ws_receive(handle: i32, buffer: *mut u8, capacity: i32, timeout_ms: i32) -> i32;
    #[link_name = "close"]
    fn ws_close(handle: i32);
}

/// Closing also ends the reader, whose `receive` then returns -1.
struct OpenSocket(i32);

impl Drop for OpenSocket {
    fn drop(&mut self) {
        unsafe { ws_close(self.0) }
    }
}

pub(super) async fn run(
    url: String,
    _user_agent: String,
    gen: u64,
    mut outgoing_rx: mpsc::UnboundedReceiver<Outgoing>,
    events: mpsc::Sender<SocketEvent>,
) {
    let (dialed_tx, dialed) = oneshot::channel();
    let (ended_tx, mut ended) = oneshot::channel();
    let reader_events = events.clone();
    let reader = std::thread::Builder::new()
        .name("replicant-ws".into())
        .spawn(move || {
            let handle = unsafe { ws_open(url.as_ptr(), url.len() as i32) };
            // The socket closes with the sent value when nobody is waiting for it any more.
            let dialed = (handle > 0).then(|| OpenSocket(handle));
            if dialed_tx.send(dialed).is_ok() && handle > 0 {
                read(handle, gen, &reader_events);
            }
            let _ = ended_tx.send(());
        });
    if reader.is_err() {
        let _ = events.send(SocketEvent::Closed { gen }).await;
        return;
    }
    let socket = tokio::select! {
        dialed = dialed => dialed.ok().flatten(),
        // Nothing but a close can be queued before the socket opens.
        _ = outgoing_rx.recv() => return,
    };
    let Some(socket) = socket else {
        let _ = events.send(SocketEvent::Closed { gen }).await;
        return;
    };
    if events.send(SocketEvent::Opened { gen }).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            outgoing = outgoing_rx.recv() => match outgoing {
                Some(Outgoing::Text(text)) => {
                    if unsafe { ws_send(socket.0, text.as_ptr(), text.len() as i32) } != 0 {
                        break;
                    }
                }
                Some(Outgoing::Close) => return,
                None => break,
            },
            _ = &mut ended => break,
        }
    }
    let _ = events.send(SocketEvent::Closed { gen }).await;
}

fn read(handle: i32, gen: u64, events: &mpsc::Sender<SocketEvent>) {
    let mut buffer = vec![0u8; FIRST_BUFFER];
    loop {
        match unsafe { ws_receive(handle, buffer.as_mut_ptr(), buffer.len() as i32, -1) } {
            -2 => buffer.resize(buffer.len() * 2, 0),
            len if len >= 0 => {
                let Ok(text) = String::from_utf8(buffer[..len as usize].to_vec()) else {
                    return;
                };
                if events
                    .blocking_send(SocketEvent::Text { gen, text })
                    .is_err()
                {
                    return;
                }
            }
            _ => return,
        }
    }
}
