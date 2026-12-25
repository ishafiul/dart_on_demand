use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UdpSocket;

/// A DNS server on this machine for tests, with these TXT records. Its
/// answers over UDP say "cut", with `cut`. Returns its address.
pub async fn fake(records: Arc<Mutex<Vec<(String, String)>>>, cut: bool) -> SocketAddr {
    fn reply(q: &[u8], records: &[(String, String)]) -> Vec<u8> {
        let (mut name, mut at) = (Vec::new(), 12);
        while q[at] != 0 {
            let n = usize::from(q[at]);
            name.push(String::from_utf8_lossy(&q[at + 1..at + 1 + n]).into_owned());
            at += 1 + n;
        }
        let name = name.join(".");
        let mine: Vec<&String> = records.iter().filter(|(n, _)| *n == name).map(|(_, v)| v).collect();
        let mut b = vec![q[0], q[1], 0x81, if mine.is_empty() { 0x83 } else { 0x80 }, 0, 1, 0, mine.len() as u8, 0, 0, 0, 0];
        b.extend(&q[12..at + 5]);
        for v in mine {
            let pieces: Vec<u8> = v.as_bytes().chunks(255).flat_map(|c| [&[c.len() as u8], c].concat()).collect();
            b.extend([&[0xc0, 12, 0, 16, 0, 1, 0, 0, 0, 60][..], &(pieces.len() as u16).to_be_bytes(), &pieces].concat());
        }
        b
    }
    let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let addr = udp.local_addr().unwrap();
    let tcp = tokio::net::TcpListener::bind(addr).await.unwrap();
    let over_tcp = records.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = tcp.accept().await {
            let mut q = vec![0u8; usize::from(s.read_u16().await.unwrap())];
            s.read_exact(&mut q).await.unwrap();
            let b = reply(&q, &over_tcp.lock().unwrap());
            s.write_all(&[&(b.len() as u16).to_be_bytes()[..], &b].concat()).await.unwrap();
        }
    });
    tokio::spawn(async move {
        let mut q = [0u8; 600];
        while let Ok((n, from)) = udp.recv_from(&mut q).await {
            let mut b = reply(&q[..n], &records.lock().unwrap());
            if cut {
                b[2] |= 2;
                b.truncate(12);
            }
            udp.send_to(&b, from).await.unwrap();
        }
    });
    addr
}
