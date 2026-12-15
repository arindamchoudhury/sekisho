//! A TLS ClientHello recorder (plan 5b, D331): what a client offers in its
//! handshake, without finishing one.
//!
//! The mock model listens here as a plain TCP server. A client that connects
//! to it over `https://` sends its ClientHello first, before it sees any
//! certificate, so reading that one record is enough to learn the SNI, the
//! key exchange groups the client supports and the key shares it sent. The
//! connection is then closed. `GET /_tls/hellos` returns the last
//! [`KEPT`] of them, oldest first, as
//! `{"sni", "supported_groups": [u16], "key_shares": [{"group", "len"}]}`.
//!
//! The parser trusts nothing: every read is bounds-checked, a record longer
//! than TLS allows is refused before it is read, a hello split over several
//! records is refused, and a peer that stalls is cut off.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};

/// How many hellos are kept; older ones are dropped.
pub const KEPT: usize = 100;

/// The longest a TLS record's plaintext may be (RFC 8446 section 5.1). A
/// ClientHello with the hybrid key share is about 1.5 KB.
const MAX_RECORD: usize = 16 * 1024;

/// How long a peer has to send its ClientHello.
const READ_TIMEOUT: Duration = Duration::from_secs(5);

const HANDSHAKE: u8 = 22;
const CLIENT_HELLO: u8 = 1;
const SERVER_NAME: u16 = 0x0000;
const SUPPORTED_GROUPS: u16 = 0x000a;
const KEY_SHARE: u16 = 0x0033;

/// One key share a client sent: its group and the length of its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyShare {
    pub group: u16,
    pub len: usize,
}

/// What a ClientHello offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hello {
    pub sni: Option<String>,
    pub supported_groups: Vec<u16>,
    pub key_shares: Vec<KeyShare>,
}

impl Hello {
    fn to_json(&self) -> Value {
        json!({
            "sni": self.sni,
            "supported_groups": self.supported_groups,
            "key_shares": self.key_shares.iter()
                .map(|k| json!({ "group": k.group, "len": k.len }))
                .collect::<Vec<_>>(),
        })
    }
}

/// Why a record was not read as a ClientHello.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// Not a handshake record, or not a ClientHello.
    NotAHello,
    /// Longer than TLS allows.
    TooLong,
    /// Cut short, or a length that points past its end.
    Truncated,
    /// A hello split over several records, which is not reassembled.
    Fragmented,
    /// Not valid UTF-8, or not a host name.
    BadName,
}

/// A cursor over bytes that never reads past the end.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Refused> {
        if self.0.len() < n {
            return Err(Refused::Truncated);
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, Refused> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, Refused> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn u24(&mut self) -> Result<usize, Refused> {
        let b = self.take(3)?;
        Ok(usize::from(b[0]) << 16 | usize::from(b[1]) << 8 | usize::from(b[2]))
    }

    /// A block with a one-byte length in front.
    fn block8(&mut self) -> Result<&'a [u8], Refused> {
        let n = usize::from(self.u8()?);
        self.take(n)
    }

    /// A block with a two-byte length in front.
    fn block16(&mut self) -> Result<&'a [u8], Refused> {
        let n = usize::from(self.u16()?);
        self.take(n)
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Parses `record`, one whole TLS record holding a ClientHello (its 5-byte
/// header included).
pub fn parse_record(record: &[u8]) -> Result<Hello, Refused> {
    let mut r = Reader(record);
    if r.u8()? != HANDSHAKE {
        return Err(Refused::NotAHello);
    }
    r.take(2)?; // the record's legacy version
    let len = usize::from(r.u16()?);
    if len > MAX_RECORD {
        return Err(Refused::TooLong);
    }
    let mut payload = Reader(r.take(len)?);
    if payload.u8()? != CLIENT_HELLO {
        return Err(Refused::NotAHello);
    }
    let body_len = payload.u24()?;
    if body_len > payload.0.len() {
        // The rest of the hello is in a later record.
        return Err(Refused::Fragmented);
    }
    let mut body = Reader(payload.take(body_len)?);

    body.take(2)?; // legacy version
    body.take(32)?; // random
    body.block8()?; // session id
    body.block16()?; // cipher suites
    body.block8()?; // compression methods
    let mut hello = Hello {
        sni: None,
        supported_groups: Vec::new(),
        key_shares: Vec::new(),
    };
    if body.is_empty() {
        return Ok(hello); // no extensions
    }
    let mut extensions = Reader(body.block16()?);
    while !extensions.is_empty() {
        let kind = extensions.u16()?;
        let mut data = Reader(extensions.block16()?);
        match kind {
            SERVER_NAME => hello.sni = host_name(&mut data)?,
            SUPPORTED_GROUPS => {
                let mut groups = Reader(data.block16()?);
                while !groups.is_empty() {
                    hello.supported_groups.push(groups.u16()?);
                }
            }
            KEY_SHARE => {
                let mut shares = Reader(data.block16()?);
                while !shares.is_empty() {
                    let group = shares.u16()?;
                    let len = shares.block16()?.len();
                    hello.key_shares.push(KeyShare { group, len });
                }
            }
            _ => {}
        }
    }
    Ok(hello)
}

/// The first `host_name` in a `server_name` extension's data.
fn host_name(data: &mut Reader) -> Result<Option<String>, Refused> {
    let mut names = Reader(data.block16()?);
    while !names.is_empty() {
        let kind = names.u8()?;
        let name = names.block16()?;
        if kind == 0 {
            let name = std::str::from_utf8(name).map_err(|_| Refused::BadName)?;
            if name.is_empty() || !name.is_ascii() {
                return Err(Refused::BadName);
            }
            return Ok(Some(name.to_owned()));
        }
    }
    Ok(None)
}

/// Reads one TLS record from `stream`, refusing one that is too long before
/// reading it, and parses it.
pub async fn read_hello<S: AsyncReadExt + Unpin>(stream: &mut S) -> Result<Hello, Refused> {
    let mut header = [0u8; 5];
    stream
        .read_exact(&mut header)
        .await
        .map_err(|_| Refused::Truncated)?;
    if header[0] != HANDSHAKE {
        return Err(Refused::NotAHello);
    }
    let len = usize::from(u16::from_be_bytes([header[3], header[4]]));
    if len > MAX_RECORD {
        return Err(Refused::TooLong);
    }
    let mut record = vec![0u8; 5 + len];
    record[..5].copy_from_slice(&header);
    stream
        .read_exact(&mut record[5..])
        .await
        .map_err(|_| Refused::Truncated)?;
    parse_record(&record)
}

/// The hellos recorded, oldest first.
pub type Hellos = Arc<Mutex<VecDeque<Hello>>>;

/// Records each connection's ClientHello, then closes it.
pub async fn serve(listener: TcpListener, hellos: Hellos) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            continue;
        };
        tokio::spawn(record_one(stream, hellos.clone()));
    }
}

async fn record_one(mut stream: TcpStream, hellos: Hellos) {
    let read = tokio::time::timeout(READ_TIMEOUT, read_hello(&mut stream)).await;
    match read {
        Ok(Ok(hello)) => {
            let mut kept = hellos.lock().unwrap();
            if kept.len() == KEPT {
                kept.pop_front();
            }
            kept.push_back(hello);
        }
        Ok(Err(why)) => eprintln!("tls recorder: refused a connection: {why:?}"),
        Err(_) => eprintln!("tls recorder: a connection sent no hello in time"),
    }
}

/// `GET /_tls/hellos`.
pub fn router(hellos: Hellos) -> Router {
    Router::new().route(
        "/_tls/hellos",
        get(move || {
            let hellos = hellos.clone();
            async move {
                let hellos = hellos.lock().unwrap();
                Json(hellos.iter().map(Hello::to_json).collect::<Vec<_>>())
            }
        }),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    /// A ClientHello record as rustls (with ring) writes it for `name`.
    fn rustls_hello(name: &'static str) -> Vec<u8> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(rustls::RootCertStore::empty())
            .with_no_client_auth();
        let mut conn =
            rustls::ClientConnection::new(Arc::new(config), name.try_into().unwrap()).unwrap();
        let mut out = Vec::new();
        conn.write_tls(&mut out).unwrap();
        out
    }

    fn put16(out: &mut Vec<u8>, n: usize) {
        out.extend_from_slice(&u16::try_from(n).unwrap().to_be_bytes());
    }

    fn extension(out: &mut Vec<u8>, kind: u16, data: &[u8]) {
        out.extend_from_slice(&kind.to_be_bytes());
        put16(out, data.len());
        out.extend_from_slice(data);
    }

    /// A ClientHello record built by hand, with a 1216-byte hybrid share
    /// first and a 32-byte X25519 share, as the gateway should send.
    fn hybrid_hello(name: &str) -> Vec<u8> {
        let mut extensions = Vec::new();
        let mut sni = Vec::new();
        put16(&mut sni, name.len() + 3);
        sni.push(0);
        put16(&mut sni, name.len());
        sni.extend_from_slice(name.as_bytes());
        extension(&mut extensions, SERVER_NAME, &sni);
        // An extension the parser must step over.
        extension(&mut extensions, 0x002b, &[2, 3, 4]);
        let mut groups = Vec::new();
        put16(&mut groups, 6);
        for g in [0x11ECu16, 0x001D, 0x0017] {
            groups.extend_from_slice(&g.to_be_bytes());
        }
        extension(&mut extensions, SUPPORTED_GROUPS, &groups);
        let mut shares = Vec::new();
        put16(&mut shares, 4 + 1216 + 4 + 32);
        for (group, len) in [(0x11ECu16, 1216usize), (0x001D, 32)] {
            shares.extend_from_slice(&group.to_be_bytes());
            put16(&mut shares, len);
            shares.extend(std::iter::repeat_n(7u8, len));
        }
        extension(&mut extensions, KEY_SHARE, &shares);

        let mut body = vec![3, 3];
        body.extend_from_slice(&[9; 32]);
        body.push(32);
        body.extend_from_slice(&[1; 32]);
        put16(&mut body, 2);
        body.extend_from_slice(&[0x13, 0x02]);
        body.extend_from_slice(&[1, 0]);
        put16(&mut body, extensions.len());
        body.extend_from_slice(&extensions);

        let mut handshake = vec![CLIENT_HELLO];
        handshake.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes()[1..]);
        handshake.extend_from_slice(&body);
        let mut record = vec![HANDSHAKE, 3, 1];
        put16(&mut record, handshake.len());
        record.extend_from_slice(&handshake);
        record
    }

    #[test]
    fn it_reads_the_sni_groups_and_shares_of_a_rustls_hello() {
        let hello = parse_record(&rustls_hello("mock-model")).unwrap();
        assert_eq!(hello.sni.as_deref(), Some("mock-model"));
        // ring offers X25519, secp256r1 and secp384r1, in that order.
        assert_eq!(hello.supported_groups, [0x001D, 0x0017, 0x0018]);
        assert_eq!(
            hello.key_shares,
            [KeyShare {
                group: 0x001D,
                len: 32
            }]
        );
    }

    #[test]
    fn it_reads_a_hybrid_share_of_1216_bytes_beside_x25519() {
        let hello = parse_record(&hybrid_hello("mock-model")).unwrap();
        assert_eq!(hello.sni.as_deref(), Some("mock-model"));
        assert_eq!(hello.supported_groups, [0x11EC, 0x001D, 0x0017]);
        assert_eq!(
            hello.key_shares,
            [
                KeyShare {
                    group: 0x11EC,
                    len: 1216
                },
                KeyShare {
                    group: 0x001D,
                    len: 32
                }
            ]
        );
        assert_eq!(
            hello.to_json()["key_shares"][0],
            json!({ "group": 4588, "len": 1216 })
        );
    }

    #[test]
    fn every_truncation_is_refused_without_a_panic() {
        for hello in [rustls_hello("mock-model"), hybrid_hello("mock-model")] {
            for cut in 0..hello.len() {
                assert!(parse_record(&hello[..cut]).is_err(), "cut at {cut}");
            }
        }
    }

    #[test]
    fn a_length_that_points_past_the_end_is_refused() {
        // Every byte set to 0xff, one at a time, never panics.
        let hello = hybrid_hello("mock-model");
        for at in 0..hello.len() {
            let mut bent = hello.clone();
            bent[at] = 0xff;
            let _ = parse_record(&bent);
        }
        // An extension that claims more than the hello holds.
        let mut bent = hello.clone();
        let last = bent.len() - 1;
        bent.truncate(last);
        assert_eq!(parse_record(&bent), Err(Refused::Truncated));
    }

    #[test]
    fn an_oversized_record_is_refused() {
        let mut record = vec![HANDSHAKE, 3, 1];
        record.extend_from_slice(&u16::try_from(MAX_RECORD + 1).unwrap().to_be_bytes());
        record.extend(std::iter::repeat_n(0, MAX_RECORD + 1));
        assert_eq!(parse_record(&record), Err(Refused::TooLong));
    }

    #[test]
    fn a_hello_split_over_two_records_is_refused() {
        let hello = hybrid_hello("mock-model");
        // Keep the handshake header's length, cut the payload.
        let mut record = hello[..5 + 4 + 40].to_vec();
        let payload = u16::try_from(record.len() - 5).unwrap().to_be_bytes();
        record[3..5].copy_from_slice(&payload);
        assert_eq!(parse_record(&record), Err(Refused::Fragmented));
    }

    #[test]
    fn something_else_is_refused() {
        assert_eq!(
            parse_record(b"GET / HTTP/1.1\r\n\r\n"),
            Err(Refused::NotAHello)
        );
        assert_eq!(parse_record(&[]), Err(Refused::Truncated));
        // A handshake record that holds a ServerHello.
        let mut record = hybrid_hello("x");
        record[5] = 2;
        assert_eq!(parse_record(&record), Err(Refused::NotAHello));
    }

    #[tokio::test]
    async fn the_listener_records_a_hello_and_the_oldest_is_dropped() {
        use tokio::io::AsyncWriteExt;

        let hellos = Hellos::default();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(serve(listener, hellos.clone()));
        for i in 0..KEPT + 2 {
            let mut s = TcpStream::connect(addr).await.unwrap();
            s.write_all(&hybrid_hello(&format!("host-{i}")))
                .await
                .unwrap();
            // The server closes after it has read the hello.
            let mut rest = Vec::new();
            let _ = s.read_to_end(&mut rest).await;
        }
        // An oversized record is recorded as nothing.
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(&[HANDSHAKE, 3, 1, 0xff, 0xff]).await.unwrap();
        let mut rest = Vec::new();
        let _ = s.read_to_end(&mut rest).await;
        let kept = hellos.lock().unwrap();
        assert_eq!(kept.len(), KEPT);
        assert_eq!(kept.front().unwrap().sni.as_deref(), Some("host-2"));
        assert_eq!(kept.back().unwrap().sni.as_deref(), Some("host-101"));
    }
}
