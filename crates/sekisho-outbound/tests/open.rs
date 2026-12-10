//! `Outbound::open`: the answer's headers at once and its body as it comes.

use std::time::{Duration, Instant};

use http::{HeaderMap, Method};
use sekisho_outbound::Outbound;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

/// A server that answers every request with two chunks, 400 ms apart.
async fn slow_server() -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut seen = Vec::new();
                let mut buffer = [0u8; 1024];
                while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = socket.read(&mut buffer).await.unwrap();
                    if n == 0 {
                        return;
                    }
                    seen.extend_from_slice(&buffer[..n]);
                }
                socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\
                          transfer-encoding: chunked\r\n\r\n5\r\nhello\r\n",
                    )
                    .await
                    .unwrap();
                tokio::time::sleep(Duration::from_millis(400)).await;
                let _ = socket.write_all(b"5\r\nworld\r\n0\r\n\r\n").await;
            });
        }
    });
    Url::parse(&format!("http://127.0.0.1:{port}/a2a")).unwrap()
}

#[tokio::test]
async fn the_body_is_read_as_it_arrives() {
    let url = slow_server().await;
    let started = Instant::now();
    let mut opened = Outbound::new(true)
        .open(
            Method::POST,
            &url,
            true,
            HeaderMap::new(),
            Some(b"{}".to_vec()),
        )
        .await
        .unwrap();
    assert_eq!(opened.status, 200);
    assert_eq!(opened.headers["content-type"], "text/event-stream");
    assert_eq!(opened.chunk().await.unwrap(), Some(b"hello".to_vec()));
    assert!(
        started.elapsed() < Duration::from_millis(300),
        "the first chunk waited for the rest: {:?}",
        started.elapsed()
    );
    assert_eq!(opened.chunk().await.unwrap(), Some(b"world".to_vec()));
    assert_eq!(opened.chunk().await.unwrap(), None);
}

#[tokio::test]
async fn a_read_that_is_dropped_loses_nothing() {
    let url = slow_server().await;
    let mut opened = Outbound::new(true)
        .open(Method::POST, &url, true, HeaderMap::new(), None)
        .await
        .unwrap();
    assert_eq!(opened.chunk().await.unwrap(), Some(b"hello".to_vec()));
    // Given up after 50 ms, then asked again.
    let waited = tokio::time::timeout(Duration::from_millis(50), opened.chunk()).await;
    assert!(waited.is_err());
    assert_eq!(opened.chunk().await.unwrap(), Some(b"world".to_vec()));
}

#[tokio::test]
async fn the_same_address_checks_apply() {
    let url = slow_server().await;
    // A private address needs the source's say-so.
    let error = Outbound::new(true)
        .open(Method::POST, &url, false, HeaderMap::new(), None)
        .await
        .unwrap_err();
    assert!(!error.is_empty());
    // Plain http only where it is allowed.
    let error = Outbound::new(false)
        .open(Method::POST, &url, true, HeaderMap::new(), None)
        .await
        .unwrap_err();
    assert!(error.contains("https"), "{error}");
    // No credentials in the URL.
    let mut with = url.clone();
    with.set_username("user").unwrap();
    let error = Outbound::new(true)
        .open(Method::POST, &with, true, HeaderMap::new(), None)
        .await
        .unwrap_err();
    assert!(error.contains("credentials"), "{error}");
}
