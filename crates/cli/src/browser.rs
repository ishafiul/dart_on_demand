//! `dod login` in the browser, like `wrangler login`:
//!
//! 1. Listen on a random loopback port; make a PKCE verifier and a `state`.
//! 2. Open `<api>/oauth/authorize?...`. The user signs in there and allows
//!    (or denies) what dod asks for.
//! 3. The browser comes back to `http://127.0.0.1:<port>/callback` with a
//!    one-time code; exchange it, with the verifier, for a token.
//!
//! The code can't be used without the verifier, which never leaves this
//! process, and the redirect can only reach this machine.
//!
//! When the browser is on another machine (`dod login` on a server, the
//! browser on a laptop), the redirect to 127.0.0.1 lands on the laptop and
//! fails to load, but its address still holds the code: paste that address
//! into the terminal instead. It's checked the same way (`state`, then the
//! code with the verifier), so a pasted address from another login is refused.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use ureq::Agent;

/// Everything dod can use; the user approves (and the service trims what
/// they can't grant, like `admin` for non-admins).
pub const SCOPES: &str = "apps:read apps:deploy env:write teams:write tokens:write admin";
/// Also asked for with `dod login --data`: what `dod logs` and `dod kv`
/// need. Not by default, since it can hold visitors' data.
pub const DATA_READ: &str = "data:read";
pub const DATA_WRITE: &str = "data:write";
const WAIT: Duration = Duration::from_secs(300);

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
}

#[derive(Deserialize)]
struct ErrorBody {
    error: String,
}

fn random(n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).expect("the OS random number generator failed");
    b
}

pub fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn dec(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 3;
                        continue;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hostname() -> String {
    std::process::Command::new("hostname")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_else(|| "unknown".into())
}

fn open_browser(url: &str) -> bool {
    if std::env::var_os("DOD_NO_BROWSER").is_some() {
        return false;
    }
    let mut cmd = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else {
        std::process::Command::new("xdg-open")
    };
    cmd.arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// The page the browser lands on after the redirect.
fn reply(mut s: &TcpStream, status: &str, title: &str, text: &str) {
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>{title}</title>\
         <body style=\"font:16px -apple-system,sans-serif;display:flex;min-height:90vh;align-items:center;justify-content:center\">\
         <div style=\"text-align:center\"><h1 style=\"font-size:22px\">{title}</h1><p>{text}</p></div>"
    );
    let _ = write!(
        s,
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = s.flush();
}

/// The query of `GET /callback?...`, or None for other requests.
fn callback_query(stream: &mut TcpStream) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 16 << 10 {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let text = String::from_utf8_lossy(&buf);
    let target = text.lines().next()?.strip_prefix("GET ")?.split(' ').next()?.to_string();
    target.strip_prefix("/callback?").map(str::to_string)
}

/// What a callback query says: the code, or why there is none. None when
/// it isn't for this login (another `state`).
fn outcome(query: &str, state: &str) -> Option<Result<String, String>> {
    if param(query, "state").as_deref() != Some(state) {
        return None;
    }
    if let Some(err) = param(query, "error") {
        return Some(Err(if err == "access_denied" { "you denied access".into() } else { format!("login failed: {err}") }));
    }
    Some(param(query, "code").ok_or_else(|| "the service sent no code".to_string()))
}

/// The query of a pasted callback address (`http://127.0.0.1:1234/callback?code=...`).
fn pasted_query(line: &str) -> Option<&str> {
    let line = line.trim();
    let (path, query) = line.split_once('?')?;
    path.ends_with("/callback").then_some(query)
}

/// Lines typed into the terminal, read on their own thread so the browser's
/// redirect can still arrive meanwhile.
fn stdin_lines() -> std::sync::mpsc::Receiver<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
}

fn param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| dec(v))
    })
}

/// The new token.
pub fn login(api: &str, data: bool) -> Result<String, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("can't listen for the browser: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let verifier = URL_SAFE_NO_PAD.encode(random(32));
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let state = URL_SAFE_NO_PAD.encode(random(16));
    let url = format!(
        "{api}/oauth/authorize?response_type=code&client_id=dod&redirect_uri={}&state={state}\
         &code_challenge={challenge}&code_challenge_method=S256&scope={}&device={}",
        enc(&redirect),
        enc(&if data { format!("{SCOPES} {DATA_READ} {DATA_WRITE}") } else { SCOPES.to_string() }),
        enc(&hostname())
    );

    if open_browser(&url) {
        println!("Opened a browser to sign in. If it didn't open, visit:");
    } else {
        println!("Open this link to sign in:");
    }
    println!("  {url}\n");
    println!("Browser on another machine? After you allow access, it ends on an address starting with");
    println!("  http://127.0.0.1:{port}/callback?code=...");
    println!("that doesn't load. Copy that address from the address bar and paste it here.\n");
    println!("Waiting for you to allow access…");

    let typed = stdin_lines();
    let deadline = Instant::now() + WAIT;
    let code = loop {
        if Instant::now() > deadline {
            return Err("timed out waiting for the browser (5 minutes). Run dod login again".into());
        }
        if let Ok(line) = typed.try_recv() {
            match pasted_query(&line).and_then(|q| outcome(q, &state)) {
                Some(Ok(code)) => break code,
                Some(Err(e)) => return Err(e),
                None if line.trim().is_empty() => {}
                None => println!("That isn't the address from this login. Paste the whole address the browser ended on (http://127.0.0.1:{port}/callback?...)."),
            }
            continue;
        }
        let mut stream = match listener.accept() {
            Ok((s, _)) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(e) => return Err(format!("waiting for the browser: {e}")),
        };
        let _ = stream.set_nonblocking(false);
        let Some(query) = callback_query(&mut stream) else {
            reply(&stream, "404 Not Found", "Not found", "");
            continue; // e.g. /favicon.ico
        };
        match outcome(&query, &state) {
            None => {
                reply(&stream, "400 Bad Request", "Login failed", "This doesn't match the login in your terminal.");
                continue; // not ours: keep waiting for the real one
            }
            Some(Ok(code)) => {
                reply(&stream, "200 OK", "Signed in to dod", "You can close this tab and go back to your terminal.");
                break code;
            }
            Some(Err(e)) => {
                reply(&stream, "200 OK", "Login failed", "You can close this tab.");
                return Err(e);
            }
        }
    };

    let agent: Agent = Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into();
    let mut resp = agent
        .post(format!("{api}/oauth/token"))
        .send_form([
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("code_verifier", verifier.as_str()),
            ("redirect_uri", redirect.as_str()),
            ("client_id", "dod"),
        ])
        .map_err(|e| format!("cannot reach {api}: {e}"))?;
    if resp.status().as_u16() != 200 {
        let text = resp.body_mut().read_to_string().unwrap_or_default();
        return Err(serde_json::from_str::<ErrorBody>(&text).map(|e| e.error).unwrap_or(text));
    }
    let t: TokenResponse = resp.body_mut().read_json().map_err(|e| format!("unexpected answer from {api}: {e}"))?;
    Ok(t.access_token)
}

#[cfg(test)]
mod tests {
    #[test]
    fn query_params() {
        let q = "code=abc&state=x%2By%3D&error=access%5Fdenied";
        assert_eq!(super::param(q, "code").as_deref(), Some("abc"));
        assert_eq!(super::param(q, "state").as_deref(), Some("x+y="));
        assert_eq!(super::param(q, "error").as_deref(), Some("access_denied"));
        assert_eq!(super::param(q, "nope"), None);
        assert_eq!(super::dec("100%"), "100%");
    }

    #[test]
    fn pasted_addresses() {
        use super::{outcome, pasted_query};
        let url = "  http://127.0.0.1:53111/callback?code=abc&state=s1 \n";
        let q = pasted_query(url).unwrap();
        assert_eq!(outcome(q, "s1"), Some(Ok("abc".into())));
        assert_eq!(outcome(q, "another login"), None);
        assert_eq!(outcome("error=access_denied&state=s1", "s1"), Some(Err("you denied access".into())));
        assert_eq!(pasted_query("abc"), None);
        assert_eq!(pasted_query("http://127.0.0.1:1/elsewhere?code=abc&state=s1"), None);
    }
}
