//! The bits of the Postgres wire protocol the pool needs on the app's side:
//! reading its startup, answering as a server, and following the message
//! stream without parsing it (to see when a query is done).

use bytes::{BufMut, BytesMut};
use tokio::io::{AsyncRead, AsyncReadExt};

const SSL_REQUEST: i32 = 80877103;
const GSSENC_REQUEST: i32 = 80877104;
const CANCEL_REQUEST: i32 = 80877102;
pub const PROTOCOL_3: i32 = 196608;

/// What an app sends first.
#[derive(Debug, PartialEq)]
pub enum First {
    /// Asks for TLS (or GSS encryption): the node says no, locally it's not needed.
    Encryption,
    Cancel { pid: i32, key: i32 },
    Startup { version: i32, params: Vec<(String, String)> },
}

pub async fn read_first<R: AsyncRead + Unpin>(r: &mut R) -> Result<First, String> {
    let len = r.read_i32().await.map_err(|e| e.to_string())?;
    if !(8..=10_000).contains(&len) {
        return Err("not a Postgres client".into());
    }
    let mut body = vec![0u8; len as usize - 4];
    r.read_exact(&mut body).await.map_err(|e| e.to_string())?;
    let code = i32::from_be_bytes(body[..4].try_into().unwrap());
    let rest = &body[4..];
    Ok(match code {
        SSL_REQUEST | GSSENC_REQUEST => First::Encryption,
        CANCEL_REQUEST if rest.len() == 8 => First::Cancel {
            pid: i32::from_be_bytes(rest[..4].try_into().unwrap()),
            key: i32::from_be_bytes(rest[4..].try_into().unwrap()),
        },
        version => {
            let mut params = Vec::new();
            let mut parts = rest.split(|b| *b == 0);
            while let (Some(k), Some(v)) = (parts.next(), parts.next()) {
                if k.is_empty() {
                    break;
                }
                params.push((String::from_utf8_lossy(k).into_owned(), String::from_utf8_lossy(v).into_owned()));
            }
            First::Startup { version, params }
        }
    })
}

/// Reads one typed message (`p`, a password) of at most `max` bytes.
pub async fn read_message<R: AsyncRead + Unpin>(r: &mut R, max: usize) -> Result<(u8, Vec<u8>), String> {
    let kind = r.read_u8().await.map_err(|e| e.to_string())?;
    let len = r.read_i32().await.map_err(|e| e.to_string())?;
    if len < 4 || len as usize - 4 > max {
        return Err("message too long".into());
    }
    let mut body = vec![0u8; len as usize - 4];
    r.read_exact(&mut body).await.map_err(|e| e.to_string())?;
    Ok((kind, body))
}

fn message(out: &mut BytesMut, kind: u8, body: &[u8]) {
    out.put_u8(kind);
    out.put_i32(body.len() as i32 + 4);
    out.put_slice(body);
}

pub fn auth_ok(out: &mut BytesMut) {
    message(out, b'R', &0i32.to_be_bytes());
}

pub fn auth_cleartext(out: &mut BytesMut) {
    message(out, b'R', &3i32.to_be_bytes());
}

pub fn parameter_status(out: &mut BytesMut, name: &str, value: &str) {
    let mut b = Vec::with_capacity(name.len() + value.len() + 2);
    b.extend_from_slice(name.as_bytes());
    b.push(0);
    b.extend_from_slice(value.as_bytes());
    b.push(0);
    message(out, b'S', &b);
}

pub fn backend_key(out: &mut BytesMut, pid: i32, key: i32) {
    let mut b = [0u8; 8];
    b[..4].copy_from_slice(&pid.to_be_bytes());
    b[4..].copy_from_slice(&key.to_be_bytes());
    message(out, b'K', &b);
}

pub fn ready(out: &mut BytesMut, status: u8) {
    message(out, b'Z', &[status]);
}

/// An `ErrorResponse` with SQLSTATE `code`.
pub fn error(out: &mut BytesMut, code: &str, msg: &str) {
    let mut b = Vec::new();
    for (t, v) in [(b'S', "FATAL"), (b'V', "FATAL"), (b'C', code), (b'M', msg)] {
        b.push(t);
        b.extend_from_slice(v.as_bytes());
        b.push(0);
    }
    b.push(0);
    message(out, b'E', &b);
}

/// A message length that can't be right: the stream isn't Postgres.
#[derive(Debug)]
pub struct BadStream;

/// Follows a stream of typed messages as bytes go by, without buffering whole
/// messages (a result row can be large).
#[derive(Default)]
pub struct Framer {
    /// Body bytes of the current message still to come.
    left: usize,
    /// The next body byte is a ReadyForQuery's transaction status.
    status_next: bool,
}

/// What `Framer::scan` saw in a buffer.
#[derive(Default, Debug, PartialEq)]
pub struct Scan {
    /// Bytes that may go on: everything but an incomplete header at the end,
    /// or everything before a Terminate.
    pub end: usize,
    /// Messages that each get one ReadyForQuery back (Query, Sync, FunctionCall).
    pub requests: u64,
    /// ReadyForQuery messages.
    pub ready: u64,
    /// The last ReadyForQuery's status (`I` idle, `T` in a transaction, `E` failed one).
    pub status: Option<u8>,
    /// A Terminate (`X`) starts at `end`.
    pub terminate: bool,
}

impl Framer {
    /// Scans `buf` from its start (bytes before were passed on). Err on a
    /// message length that isn't valid.
    pub fn scan(&mut self, buf: &[u8]) -> Result<Scan, BadStream> {
        let mut s = Scan::default();
        let mut i = 0;
        loop {
            if self.left > 0 {
                let take = self.left.min(buf.len() - i);
                if take == 0 {
                    break;
                }
                if self.status_next {
                    s.status = Some(buf[i]);
                    self.status_next = false;
                }
                i += take;
                self.left -= take;
                continue;
            }
            if buf.len() - i < 5 {
                break;
            }
            let kind = buf[i];
            let len = i32::from_be_bytes(buf[i + 1..i + 5].try_into().unwrap());
            if len < 4 {
                return Err(BadStream);
            }
            match kind {
                b'X' => {
                    s.terminate = true;
                    break;
                }
                b'Q' | b'S' | b'F' => s.requests += 1,
                b'Z' => {
                    s.ready += 1;
                    self.status_next = true;
                }
                _ => {}
            }
            self.left = len as usize - 4;
            i += 5;
        }
        s.end = i;
        Ok(s)
    }

    /// Between messages, with nothing half-read.
    pub fn at_boundary(&self) -> bool {
        self.left == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut b = BytesMut::new();
        message(&mut b, kind, body);
        b.to_vec()
    }

    #[test]
    fn follows_requests_and_ready_across_reads() {
        let mut f = Framer::default();
        let mut stream = msg(b'Q', b"select 1\0");
        stream.extend(msg(b'P', b"\0select 2\0\0\0"));
        stream.extend(msg(b'S', b""));
        let s = f.scan(&stream).unwrap();
        assert_eq!((s.end, s.requests), (stream.len(), 2));

        // A ReadyForQuery split in the middle of its header, then of its body.
        let mut f = Framer::default();
        let mut out = msg(b'D', b"rowdata");
        out.extend(msg(b'Z', b"T"));
        let cut = out.len() - 4;
        let s1 = f.scan(&out[..cut]).unwrap();
        assert_eq!((s1.end, s1.ready), (out.len() - 6, 0)); // header incomplete: held back
        let s2 = f.scan(&out[s1.end..]).unwrap();
        assert_eq!((s2.ready, s2.status), (1, Some(b'T')));
        assert!(f.at_boundary());
    }

    #[test]
    fn stops_before_terminate() {
        let mut f = Framer::default();
        let mut stream = msg(b'Q', b"select 1\0");
        let before = stream.len();
        stream.extend(msg(b'X', b""));
        let s = f.scan(&stream).unwrap();
        assert!(s.terminate);
        assert_eq!(s.end, before);
    }

    #[test]
    fn large_bodies_pass_through_in_pieces() {
        let mut f = Framer::default();
        let big = msg(b'D', &vec![7u8; 100_000]);
        let s = f.scan(&big[..5000]).unwrap();
        assert_eq!(s.end, 5000);
        assert!(!f.at_boundary());
        let s = f.scan(&big[5000..]).unwrap();
        assert_eq!(s.end, big.len() - 5000);
        assert!(f.at_boundary());
        assert!(Framer::default().scan(&[b'Q', 0, 0, 0, 2]).is_err());
    }

    #[tokio::test]
    async fn reads_startup_and_requests() {
        let mut b = BytesMut::new();
        postgres_protocol::message::frontend::startup_message([("user", "shop"), ("database", "orders")], &mut b).unwrap();
        let first = read_first(&mut &b[..]).await.unwrap();
        assert_eq!(
            first,
            First::Startup { version: PROTOCOL_3, params: vec![("user".into(), "shop".into()), ("database".into(), "orders".into())] }
        );
        let mut b = BytesMut::new();
        postgres_protocol::message::frontend::ssl_request(&mut b);
        assert_eq!(read_first(&mut &b[..]).await.unwrap(), First::Encryption);
        let mut b = BytesMut::new();
        postgres_protocol::message::frontend::cancel_request(12, 34, &mut b);
        assert_eq!(read_first(&mut &b[..]).await.unwrap(), First::Cancel { pid: 12, key: 34 });
    }
}
