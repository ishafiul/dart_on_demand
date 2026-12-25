//! The real program, told to stop as systemd does it.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Service(Child);

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn sigterm_lets_a_request_finish() {
    // Given a service in the middle of receiving a request
    let dir = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let child = Command::new(env!("CARGO_BIN_EXE_api"))
        .current_dir(dir.path())
        .env_clear()
        .env("API_ADDR", format!("127.0.0.1:{port}"))
        .env("API_DATABASE_URL", format!("sqlite://{}?mode=rwc", dir.path().join("api.db").display()))
        .env("API_SECRET_KEY_FILE", dir.path().join("key"))
        .env("API_UPDATE_CHECK", "off")
        .env("RUNTIME_BUCKET", dir.path().join("bucket"))
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut service = Service(child);
    let started = Instant::now();
    let mut conn = loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(c) => break c,
            Err(e) if started.elapsed() > Duration::from_secs(20) => panic!("the service didn't start: {e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    conn.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let body = "email=a%40example.com&password=wrong";
    write!(conn, "POST /login HTTP/1.1\r\nhost: x\r\ncontent-type: application/x-www-form-urlencoded\r\ncontent-length: {}\r\n\r\n", body.len()).unwrap();
    conn.write_all(&body.as_bytes()[..10]).unwrap();
    std::thread::sleep(Duration::from_millis(300));

    // When it gets SIGTERM, and the rest comes after
    assert!(Command::new("kill").arg(service.0.id().to_string()).status().unwrap().success());
    std::thread::sleep(Duration::from_millis(500));
    assert!(service.0.try_wait().unwrap().is_none(), "it waits for the request");
    conn.write_all(&body.as_bytes()[10..]).unwrap();

    // Then the request gets its answer, and the service stops by itself
    let mut answer = String::new();
    let _ = conn.read_to_string(&mut answer);
    assert!(answer.starts_with("HTTP/1.1 "), "{answer:?}");
    let asked = Instant::now();
    let status = loop {
        match service.0.try_wait().unwrap() {
            Some(s) => break s,
            None if asked.elapsed() > Duration::from_secs(10) => panic!("it didn't stop"),
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    assert!(status.success(), "{status}");
}
