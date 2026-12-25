//! Reads a name's TXT records from DNS, to see who controls it. One question
//! to the machine's own resolvers (`/etc/resolv.conf`), over UDP, and over TCP
//! when the answer doesn't fit.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};

const TXT: u16 = 16;
const TIMEOUT: Duration = Duration::from_secs(3);
/// The longest answer over UDP we ask for: fits in one packet everywhere.
const UDP_SIZE: u16 = 1232;

/// Who to ask.
#[derive(Clone, Debug)]
pub struct Resolver(Vec<SocketAddr>);

impl Resolver {
    pub fn system() -> Resolver {
        Resolver(servers(&std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default()))
    }

    pub fn at(server: SocketAddr) -> Resolver {
        Resolver(vec![server])
    }

    /// The TXT records of `name`; none if it has none or doesn't exist.
    pub async fn txt(&self, name: &str) -> Result<Vec<String>, String> {
        let mut last = "no DNS server is set up on this machine".to_string();
        for server in &self.0 {
            match ask(*server, name).await {
                Ok(v) => return Ok(v),
                Err(e) => last = format!("the DNS server {}: {e}", server.ip()),
            }
        }
        Err(last)
    }
}

/// The `nameserver` lines of a resolv.conf; this machine if there are none,
/// as the C library does.
fn servers(conf: &str) -> Vec<SocketAddr> {
    let found: Vec<SocketAddr> = conf
        .lines()
        .filter_map(|l| l.trim().strip_prefix("nameserver")?.split_whitespace().next()?.parse::<IpAddr>().ok())
        .map(|ip| SocketAddr::new(ip, 53))
        .collect();
    if found.is_empty() { vec![SocketAddr::new(Ipv4Addr::LOCALHOST.into(), 53)] } else { found }
}

async fn ask(server: SocketAddr, name: &str) -> Result<Vec<String>, String> {
    let mut id = [0u8; 2];
    getrandom::fill(&mut id).map_err(|e| e.to_string())?;
    let q = question(id, name)?;
    let late = |_| "no answer".to_string();
    let udp = tokio::time::timeout(TIMEOUT, over_udp(server, &q)).await.map_err(late)??;
    if let Some(v) = answers(&udp, &q)? {
        return Ok(v);
    }
    let tcp = tokio::time::timeout(TIMEOUT, over_tcp(server, &q)).await.map_err(late)??;
    answers(&tcp, &q)?.ok_or_else(|| "a cut answer".into())
}

async fn over_udp(server: SocketAddr, q: &[u8]) -> Result<Vec<u8>, String> {
    let local: SocketAddr = if server.is_ipv4() { ([0, 0, 0, 0], 0).into() } else { ([0u16; 8], 0).into() };
    let s = UdpSocket::bind(local).await.map_err(|e| e.to_string())?;
    // Connected: only that server's packets arrive.
    s.connect(server).await.map_err(|e| e.to_string())?;
    s.send(q).await.map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; usize::from(UDP_SIZE)];
    loop {
        let n = s.recv(&mut buf).await.map_err(|e| e.to_string())?;
        // Another id: not the answer to this question.
        if n >= 12 && buf[..2] == q[..2] {
            buf.truncate(n);
            return Ok(buf);
        }
    }
}

async fn over_tcp(server: SocketAddr, q: &[u8]) -> Result<Vec<u8>, String> {
    let go = async {
        let mut s = TcpStream::connect(server).await?;
        s.write_all(&(q.len() as u16).to_be_bytes()).await?;
        s.write_all(q).await?;
        let mut buf = vec![0u8; usize::from(s.read_u16().await?)];
        s.read_exact(&mut buf).await?;
        Ok(buf)
    };
    go.await.map_err(|e: std::io::Error| e.to_string())
}

/// A question for `name`'s TXT records, saying how long an answer may be.
fn question(id: [u8; 2], name: &str) -> Result<Vec<u8>, String> {
    // Recursion wanted; one question and one extra record (EDNS).
    let mut q = vec![id[0], id[1], 1, 0, 0, 1, 0, 0, 0, 0, 0, 1];
    for label in name.trim_end_matches('.').split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err(format!("{name:?} is not a domain name"));
        }
        q.push(label.len() as u8);
        q.extend(label.bytes());
    }
    q.push(0);
    q.extend([TXT.to_be_bytes(), 1u16.to_be_bytes()].concat());
    q.extend([&[0, 0, 41][..], &UDP_SIZE.to_be_bytes(), &[0; 6]].concat());
    Ok(q)
}

/// The TXT records in answer `b` to question `q`; None if it was cut and has
/// to be asked over TCP.
fn answers(b: &[u8], q: &[u8]) -> Result<Option<Vec<String>>, String> {
    let broken = || "an answer that can't be read".to_string();
    let u16_at = |i: usize| Some(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]));
    // An answer (not a question) to this question.
    if b.len() < 12 || b[..2] != q[..2] || b[2] & 0x80 == 0 {
        return Err(broken());
    }
    if b[2] & 0x02 != 0 {
        return Ok(None);
    }
    match b[3] & 0x0f {
        0 => {}
        3 => return Ok(Some(Vec::new())), // no such name
        code => return Err(format!("it answered with error {code}")),
    }
    let (questions, records) = (u16_at(4).ok_or_else(broken)?, u16_at(6).ok_or_else(broken)?);
    let mut at = 12;
    for _ in 0..questions {
        at = after_name(b, at).ok_or_else(broken)? + 4;
    }
    let mut found = Vec::new();
    for _ in 0..records {
        at = after_name(b, at).ok_or_else(broken)?;
        let (kind, len) = (u16_at(at).ok_or_else(broken)?, u16_at(at + 8).ok_or_else(broken)?);
        at += 10;
        let data = b.get(at..at + usize::from(len)).ok_or_else(broken)?;
        at += usize::from(len);
        if kind == TXT {
            // One value, in pieces of at most 255 bytes.
            let (mut text, mut rest) = (Vec::new(), data);
            while let Some((n, more)) = rest.split_first() {
                text.extend(more.get(..usize::from(*n)).ok_or_else(broken)?);
                rest = &more[usize::from(*n)..];
            }
            found.push(String::from_utf8_lossy(&text).into_owned());
        }
    }
    Ok(Some(found))
}

/// Where a name that starts at `at` ends: its labels, up to an empty one or a
/// pointer to the rest elsewhere.
fn after_name(b: &[u8], mut at: usize) -> Option<usize> {
    loop {
        match *b.get(at)? {
            0 => return Some(at + 1),
            n if n & 0xc0 == 0xc0 => return Some(at + 2),
            n => at += 1 + usize::from(n),
        }
    }
}

#[cfg(test)]
#[path = "../../tests/support/dns.rs"]
mod fake_dns;

#[cfg(test)]
mod tests {
    use super::*;
    use super::fake_dns::fake;
    use std::sync::{Arc, Mutex};

    #[test]
    fn resolv_conf() {
        let s = servers("# a comment\nsearch lan\nnameserver 127.0.0.53\n nameserver fd00::1 \nnameserver fe80::1%eth0\n");
        assert_eq!(s, ["127.0.0.53:53".parse().unwrap(), "[fd00::1]:53".parse::<SocketAddr>().unwrap()]);
        assert_eq!(servers(""), ["127.0.0.1:53".parse().unwrap()]);
    }

    #[tokio::test]
    async fn txt_records_over_udp_and_tcp() {
        let long = "x".repeat(600);
        let records = [("_dod.example.com", "one"), ("_dod.example.com", long.as_str()), ("other.com", "no")];
        let records: Vec<(String, String)> = records.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
        for cut in [false, true] {
            let r = Resolver::at(fake(Arc::new(Mutex::new(records.clone())), cut).await);
            assert_eq!(r.txt("_dod.example.com").await.unwrap(), ["one", &long], "cut: {cut}");
            assert!(r.txt("nothing.example.com").await.unwrap().is_empty());
        }
        assert!(question([0, 0], "a..b").is_err());
    }

    #[test]
    fn a_broken_answer_is_an_error() {
        let q = question([7, 8], "a.com").unwrap();
        let head = |flags: u8, code: u8, answers: u8| [&[7, 8, flags, code, 0, 1, 0, answers, 0, 0, 0, 0][..], &q[12..q.len() - 11]].concat();
        assert_eq!(answers(&head(0x81, 0x80, 0), &q).unwrap(), Some(vec![]));
        assert!(answers(&head(0x81, 0x82, 0), &q).unwrap_err().contains("error 2"));
        assert!(answers(&head(0x01, 0x00, 0), &q).is_err(), "a question");
        let record = |len: u8, data: &[u8]| [&head(0x81, 0x80, 1)[..], &[0xc0, 12, 0, 16, 0, 1, 0, 0, 0, 60, 0, len], data].concat();
        assert_eq!(answers(&record(3, &[2, b'h', b'i']), &q).unwrap(), Some(vec!["hi".into()]));
        for (len, data) in [(9, &[2, b'h', b'i'][..]), (3, &[200, b'h', b'i']), (0, &[])] {
            let b = record(len, data);
            // Cut anywhere, it's an error and never a panic.
            for n in 0..b.len() {
                assert!(answers(&b[..n], &q).is_err(), "{n}");
            }
        }
        assert!(answers(&record(3, &[200, b'h', b'i']), &q).is_err(), "a piece longer than the record");
        assert!(answers(&record(9, &[2, b'h', b'i']), &q).is_err(), "a record longer than the answer");
    }
}
