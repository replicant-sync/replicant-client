//! Dials with tokio-tungstenite and runs the connection.

use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::USER_AGENT;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::{self, Message};

use super::{Outgoing, SocketEvent};
use crate::engine::types::ServerError;

pub(super) async fn run(
    url: String,
    user_agent: String,
    gen: u64,
    mut outgoing_rx: mpsc::UnboundedReceiver<Outgoing>,
    events: mpsc::Sender<SocketEvent>,
) {
    let Ok(mut request) = url.into_client_request() else {
        let _ = events.send(SocketEvent::Closed { gen }).await;
        return;
    };
    if let Ok(value) = HeaderValue::from_str(&user_agent) {
        request.headers_mut().insert(USER_AGENT, value);
    }
    let dialed = tokio::select! {
        dialed = tokio_tungstenite::connect_async(request) => dialed,
        // Nothing but a close can be queued before the socket opens.
        _ = outgoing_rx.recv() => return,
    };
    let ws = match dialed {
        Ok((ws, _response)) => ws,
        Err(error) => {
            let event = match refusal(&error) {
                Some(error) => SocketEvent::Refused { gen, error },
                None => SocketEvent::Closed { gen },
            };
            let _ = events.send(event).await;
            return;
        }
    };
    if events.send(SocketEvent::Opened { gen }).await.is_err() {
        return;
    }
    let (mut sink, mut stream) = ws.split();
    loop {
        tokio::select! {
            outgoing = outgoing_rx.recv() => match outgoing {
                Some(Outgoing::Text(text)) => {
                    if sink.send(Message::Text(text)).await.is_err() {
                        break;
                    }
                }
                Some(Outgoing::Close) => {
                    let _ = sink.send(Message::Close(None)).await;
                    return;
                }
                None => break,
            },
            message = stream.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    if events.send(SocketEvent::Text { gen, text }).await.is_err() {
                        return;
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
        }
    }
    let _ = events.send(SocketEvent::Closed { gen }).await;
}

fn refusal(error: &tungstenite::Error) -> Option<ServerError> {
    match error {
        tungstenite::Error::Http(response) if response.status().as_u16() == 426 => {
            let mut update_required = ServerError::new("update_required");
            update_required.is_fatal = true;
            Some(update_required)
        }
        _ => None,
    }
}
