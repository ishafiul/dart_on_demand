//! `dod mcp` as an assistant's app runs it: the real program, its stdin and
//! stdout, and a stand-in for the deploy service.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use serde_json::{json, Value};

/// Answers `GET /v1/setup`, `GET /v1/me`, `POST /oauth/token` and, slowly,
/// `GET /v1/apps`.
fn service() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            std::thread::spawn(move || serve(s));
        }
    });
    at
}

fn serve(mut s: TcpStream) {
    let mut r = BufReader::new(s.try_clone().unwrap());
    let (mut head, mut length) = (String::new(), 0);
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = n.trim().parse().unwrap();
        }
        if line == "\r\n" {
            break;
        }
        head.push_str(&line);
    }
    r.read_exact(&mut vec![0; length]).unwrap();
    let signed_in = head.contains("Bearer dod_test") || head.contains("bearer dod_test");
    let (status, body) = match head.split(' ').nth(1).unwrap() {
        "/v1/setup" => (200, json!({ "needed": false })),
        "/oauth/token" => (200, json!({ "access_token": "dod_test" })),
        "/v1/me" if signed_in => {
            (200, json!({ "email": "ada@example.com", "admin": false, "teams": [{ "name": "ada", "role": "owner" }], "scopes": ["apps:read"] }))
        }
        "/v1/apps" => {
            std::thread::sleep(Duration::from_secs(20));
            (200, json!([]))
        }
        _ => (401, json!({ "error": "sign in" })),
    };
    let body = body.to_string();
    let _ = write!(s, "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
}

struct Client {
    child: Child,
    stdin: Option<ChildStdin>,
    from: Receiver<Value>,
    home: PathBuf,
    next: u64,
}

impl Client {
    fn start(name: &str, args: &[&str]) -> Client {
        let home = std::env::temp_dir().join(format!("dod-mcp-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_dod"))
            .arg("mcp")
            .args(args)
            .env("XDG_CONFIG_HOME", &home) // never this computer's own sign-in
            .env("DOD_NO_BROWSER", "1")
            .env_remove("DOD_API")
            .env_remove("DOD_TOKEN")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (tx, from) = channel();
        let out = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let m = serde_json::from_str(&line).unwrap_or_else(|_| panic!("not a message: {line}"));
                if tx.send(m).is_err() {
                    break;
                }
            }
        });
        Client { stdin: child.stdin.take(), child, from, home, next: 0 }
    }

    fn send(&mut self, m: Value) {
        writeln!(self.stdin.as_mut().unwrap(), "{m}").unwrap();
    }

    fn receive(&self) -> Value {
        self.from.recv_timeout(Duration::from_secs(15)).expect("no answer")
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        let m = self.receive();
        assert_eq!(m["id"], id, "{m}");
        m
    }

    /// A tool's text, and whether it failed.
    fn call(&mut self, tool: &str, args: Value) -> (String, bool) {
        let m = self.request("tools/call", json!({ "name": tool, "arguments": args }));
        let r = &m["result"];
        (r["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{m}")).to_string(), r["isError"].as_bool().unwrap())
    }

    fn config(&self) -> String {
        std::fs::read_to_string(self.home.join("dod/config.toml")).unwrap_or_default()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

#[test]
fn starts_the_old_way_and_the_new_way() {
    let mut c = Client::start("versions", &[]);
    let m = c.request("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } }));
    assert_eq!(m["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(m["result"]["serverInfo"]["name"], "dod");
    c.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })); // no answer
    assert_eq!(c.request("ping", json!({}))["result"], json!({}));
    let old = c.request("tools/list", json!({}));
    assert!(old["result"].get("resultType").is_none());

    let meta = |v: &str| json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": v, "io.modelcontextprotocol/clientCapabilities": {} } });
    let m = c.request("server/discover", meta("2026-07-28"));
    assert_eq!(m["result"]["supportedVersions"][0], "2026-07-28");
    assert_eq!(m["result"]["resultType"], "complete");
    let new = c.request("tools/list", meta("2026-07-28"));
    assert_eq!(new["result"]["resultType"], "complete");
    assert!(new["result"]["ttlMs"].is_u64() && new["result"]["cacheScope"].is_string());
    assert_eq!(new["result"]["tools"], old["result"]["tools"]);
    let m = c.request("tools/list", meta("1900-01-01"));
    assert_eq!(m["error"]["code"], -32022);
    assert_eq!(m["error"]["data"]["requested"], "1900-01-01");

    assert_eq!(c.request("nope", json!({}))["error"]["code"], -32601);
    assert_eq!(c.request("tools/call", json!({ "name": "nope" }))["error"]["code"], -32602);
    writeln!(c.stdin.as_mut().unwrap(), "not json").unwrap();
    assert_eq!(c.receive()["error"]["code"], -32700);
}

#[test]
fn sets_the_server_and_signs_in() {
    let api = service();
    let mut c = Client::start("setup", &[]);
    assert!(c.call("status", json!({})).0.contains("No server is set"));
    assert!(c.call("login", json!({})).1);
    assert!(c.call("apps", json!({})).0.contains("not signed in"));

    // Nothing there: nothing saved.
    let (text, failed) = c.call("set_server", json!({ "url": "http://127.0.0.1:1" }));
    assert!(failed && text.contains("can't reach"), "{text}");
    assert_eq!(c.config(), "");

    let (text, failed) = c.call("set_server", json!({ "url": format!("{api}/console/apps") }));
    assert!(!failed && text.contains(&api), "{text}");
    assert!(c.config().contains(&api));
    assert!(c.call("status", json!({})).0.contains("Not signed in"));

    let (text, failed) = c.call("login", json!({ "data": true }));
    assert!(!failed, "{text}");
    let link = text.lines().map(str::trim).find(|l| l.contains("/oauth/authorize?")).unwrap().to_string();
    assert!(link.contains("data%3Aread"), "{link}");
    assert!(c.call("status", json!({})).0.contains("Waiting for the user"));

    // The user allows it, in a browser that ends on this address.
    let param = |k: &str| link.split(['?', '&']).find_map(|p| p.strip_prefix(&format!("{k}="))).unwrap().to_string();
    let back = param("redirect_uri").replace("%3A", ":").replace("%2F", "/");
    let (_, failed) = c.call("login", json!({ "callback_url": format!("{back}?code=abc&state={}", param("state")) }));
    assert!(!failed);
    let (text, _) = c.call("status", json!({ "wait": 10 }));
    assert!(text.contains("Signed in as ada@example.com"), "{text}");
    assert!(c.config().contains("dod_test"));
    assert!(!text.contains("dod_test"));

    // The token stays with its server.
    let (text, failed) = c.call("set_server", json!({ "url": service() }));
    assert!(failed && text.contains("logout"), "{text}");
    assert!(c.config().contains(&api));
}

#[test]
fn cancels_a_call_and_answers_others_meanwhile() {
    let api = service();
    let mut c = Client::start("cancel", &[]);
    std::fs::create_dir_all(c.home.join("dod")).unwrap();
    std::fs::write(c.home.join("dod/config.toml"), format!("api = \"{api}\"\ntoken = \"dod_test\"\n")).unwrap();
    c.send(json!({ "jsonrpc": "2.0", "id": "slow", "method": "tools/call", "params": { "name": "apps", "arguments": {} } }));
    assert!(c.call("whoami", json!({})).0.contains("ada@example.com"));
    c.send(json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": "slow" } }));
    assert!(c.from.recv_timeout(Duration::from_secs(1)).is_err(), "a cancelled call has no answer");

    // The server ends with its stdin, though a call still runs.
    c.send(json!({ "jsonrpc": "2.0", "id": "slow", "method": "tools/call", "params": { "name": "apps", "arguments": {} } }));
    c.stdin = None;
    for _ in 0..100 {
        if let Some(s) = c.child.try_wait().unwrap() {
            assert!(s.success());
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("it goes on without a client");
}

#[test]
fn builds_say_how_far_they_are_and_guides_are_there() {
    let mut c = Client::start("misc", &[]);
    let (text, failed) = c.call("guide", json!({ "topic": "convert" }));
    assert!(!failed && text.contains("bindApp"));
    assert!(c.call("guide", json!({ "topic": "../x" })).1);

    let dir = c.home.join("site");
    std::fs::create_dir_all(&dir).unwrap();
    c.send(json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {
        "name": "build", "arguments": { "dir": dir }, "_meta": { "progressToken": "p" } } }));
    let m = c.receive();
    assert_eq!((&m["method"], &m["params"]["progressToken"]), (&json!("notifications/progress"), &json!("p")));
    let m = c.receive();
    assert_eq!(m["result"]["isError"], true);
    assert!(m["result"]["content"][0]["text"].as_str().unwrap().contains("pubspec.yaml"), "{m}");
}

#[test]
fn read_only_has_no_tool_that_changes_something() {
    let mut c = Client::start("readonly", &["--read-only"]);
    let m = c.request("tools/list", json!({}));
    let tools = m["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["name"] == "logs") && tools.iter().any(|t| t["name"] == "guide"));
    assert!(tools.iter().all(|t| t["annotations"]["readOnlyHint"] == true));
    for name in ["deploy", "set_server", "login"] {
        assert!(c.request("tools/call", json!({ "name": name, "arguments": {} }))["error"].is_object());
    }
}
