//! The screen of a virtual machine through a panel.

use airlink_desktop_core::panel::Client;
use airlink_desktop_core::term::{In, Note, Out, Sessions, Sink};
use airlink_desktop_core::vault::Panel;
use futures_util::{SinkExt, StreamExt};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::protocol::CloseFrame;

#[tokio::test]
async fn carries_the_bytes_of_a_screen_both_ways() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move {
        let (s, _) = l.accept().await.unwrap();
        #[allow(clippy::result_large_err)]
        let check = |r: &Request, a: Response| {
            assert_eq!(r.uri().path(), "/api/v1/vms/v1/screen");
            assert_eq!(r.headers()["authorization"], "Bearer secret");
            Ok(a)
        };
        let mut ws = tokio_tungstenite::accept_hdr_async(s, check).await.unwrap();
        ws.send(Message::Binary(b"RFB 003.008\n".as_ref().into())).await.unwrap();
        let answer = loop {
            if let Message::Binary(b) = ws.next().await.unwrap().unwrap() {
                break b;
            }
        };
        ws.send(Message::Binary(answer)).await.unwrap();
        ws.close(Some(CloseFrame { code: 4409.into(), reason: "vm_off".into() })).await.unwrap();
        while ws.next().await.is_some() {}
    });
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sink: Sink = Arc::new(move |o| {
        let _ = tx.send(o);
    });
    let panel = Panel { url, token: "secret".into(), ..Default::default() };
    let c = Client::new(panel).unwrap();
    let all = Arc::new(Sessions::default());
    let id = all.run(all.add(sink), |rx, out| async move { c.screen("v1", rx, out).await });
    let mut next = async || tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
    // First that the line is open, then the first words of the machine
    assert!(matches!(next().await, Out::Note(Note::Live)));
    assert!(matches!(next().await, Out::Data(b) if &b[..] == b"RFB 003.008\n"));
    let input = [0u8, 255, 128, 10, 200];
    all.send(&id, In::Data(input.to_vec().into())).await.unwrap();
    assert!(matches!(next().await, Out::Data(b) if b[..] == input));
    assert!(matches!(next().await, Out::Note(Note::Closed { error: Some(e), .. }) if e.is("vm_off")));
}
