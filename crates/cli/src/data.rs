//! `dod kv`: an app's stored data, read and changed from outside it.

use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;

use crate::remote::{Client, KvEntry};
use crate::{app_name, browser, mb, KvCmd};

/// Sent together by an import: both well under what the service takes.
const CHUNK_KEYS: usize = 500;
const CHUNK_BYTES: usize = 2 << 20;

/// Says what to do about a login that may not reach data.
fn allowed(e: String) -> String {
    match e.contains(browser::DATA_READ) || e.contains(browser::DATA_WRITE) {
        true => format!(
            "this login may not reach what apps store: run `dod login --data` (or use a token with {} to read, {} to change)",
            browser::DATA_READ,
            browser::DATA_WRITE
        ),
        false => e,
    }
}

/// A closed pipe (`dod kv export … | head`) ends it quietly.
fn printed(r: std::io::Result<()>) -> Result<(), String> {
    match r {
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => std::process::exit(0),
        r => r.map_err(|e| e.to_string()),
    }
}

fn when(ms: Option<u64>) -> String {
    let at = ms.and_then(|ms| chrono::DateTime::from_timestamp_millis(ms as i64));
    at.map_or("never expires".into(), |at| format!("expires {}", at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S")))
}

/// Names can hold anything; control characters could change the terminal.
fn shown(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { '\u{fffd}' } else { c }).collect()
}

fn read_input(file: Option<&Path>) -> Result<Box<dyn BufRead>, String> {
    Ok(match file.filter(|f| *f != Path::new("-")) {
        Some(f) => Box::new(std::io::BufReader::new(std::fs::File::open(f).map_err(|e| format!("{}: {e}", f.display()))?)),
        None => Box::new(std::io::stdin().lock()),
    })
}

fn entry(key: String, value: Vec<u8>, ttl: Option<f64>) -> KvEntry {
    let (value, base64) = match String::from_utf8(value) {
        Ok(t) => (Some(t), None),
        Err(e) => (None, Some(STANDARD.encode(e.as_bytes()))),
    };
    KvEntry { key, value, base64, expires_at: None, ttl }
}

pub fn kv(c: &Client, cmd: KvCmd) -> Result<(), String> {
    match cmd {
        KvCmd::List { store: None, app, .. } => {
            let app = app_name(app)?;
            let o = c.kv(&app)?;
            if o.stores.is_empty() {
                println!("{app} has no key-value stores: declare one in its settings as [[kv]]");
            }
            for s in &o.stores {
                let gone = if s.declared { "" } else { "  (not in its settings any more)" };
                println!("{:<24} {:>8} keys {:>10} {:>8} writes this month{gone}", s.binding, s.keys, mb(s.bytes), s.writes);
            }
        }
        KvCmd::List { store: Some(store), prefix, app } => {
            let app = app_name(app)?;
            let mut out = std::io::stdout().lock();
            let mut cursor = None;
            loop {
                let page = c.kv_keys(&app, &store, prefix.as_deref(), cursor.as_deref()).map_err(allowed)?;
                for k in &page.keys {
                    printed(writeln!(out, "{:<48} {:>9} bytes  {}", shown(&k.name), k.size, when(k.expires_at)))?;
                }
                cursor = page.cursor;
                if cursor.is_none() {
                    return Ok(());
                }
            }
        }
        KvCmd::Get { store, key, app } => {
            let page = c.kv_entries(&app_name(app)?, &store, Some(&key), None, 1).map_err(allowed)?;
            // The key itself comes first of those that start with it.
            let e = page.entries.into_iter().find(|e| e.key == key).ok_or_else(|| format!("no key {key:?} in {store}"))?;
            let value = match (e.value, e.base64) {
                (Some(t), _) => t.into_bytes(),
                (None, b) => STANDARD.decode(b.unwrap_or_default()).map_err(|e| format!("unexpected answer: {e}"))?,
            };
            let mut out = std::io::stdout().lock();
            printed(out.write_all(&value).and_then(|_| out.flush()))?;
        }
        KvCmd::Set { store, key, value, file, ttl, app } => {
            let app = app_name(app)?;
            let value = match value {
                Some(v) => v.into_bytes(),
                None => {
                    let mut v = Vec::new();
                    read_input(file.as_deref())?.read_to_end(&mut v).map_err(|e| e.to_string())?;
                    v
                }
            };
            c.kv_set(&app, &store, &[entry(key.clone(), value, ttl)]).map_err(allowed)?;
            println!("{app}: {store} {} is set", shown(&key));
        }
        KvCmd::Delete { store, keys, app } => {
            let app = app_name(app)?;
            for k in &keys {
                c.kv_delete(&app, &store, k).map_err(allowed)?;
                println!("{app}: {store} {} is deleted", shown(k));
            }
        }
        KvCmd::Export { store, prefix, app } => {
            let app = app_name(app)?;
            let mut out = std::io::stdout().lock();
            let (mut cursor, mut n) = (None, 0);
            loop {
                let page = c.kv_entries(&app, &store, prefix.as_deref(), cursor.as_deref(), 1000).map_err(allowed)?;
                for e in &page.entries {
                    printed(writeln!(out, "{}", serde_json::to_string(e).map_err(|e| e.to_string())?))?;
                }
                n += page.entries.len();
                cursor = page.cursor;
                if cursor.is_none() {
                    break;
                }
            }
            printed(out.flush())?;
            eprintln!("{n} keys exported from {store} of {app}");
        }
        KvCmd::Import { store, file, app } => import(c, &app_name(app)?, &store, file)?,
    }
    Ok(())
}

fn import(c: &Client, app: &str, store: &str, file: PathBuf) -> Result<(), String> {
    let (mut chunk, mut size) = (Vec::new(), 0);
    let (mut written, mut expired, mut sent_up_to) = (0, 0, 0);
    let mut send = |chunk: &mut Vec<KvEntry>, line: usize| -> Result<(), String> {
        if !chunk.is_empty() {
            let done = c.kv_set(app, store, chunk).map_err(|e| {
                format!("{}; lines 1 to {sent_up_to} are in {store}, and running it again is fine", allowed(e))
            })?;
            (written, expired) = (written + done.written, expired + done.expired);
            sent_up_to = line;
            chunk.clear();
        }
        Ok(())
    };
    let mut last = 0;
    for (n, line) in read_input(Some(&file))?.lines().enumerate() {
        let line = line.map_err(|e| format!("line {}: {e}", n + 1))?;
        if line.trim().is_empty() {
            continue;
        }
        let e: KvEntry = serde_json::from_str(&line)
            .map_err(|e| format!("line {}: {e}. Each line is one key, like {{\"key\": \"user:1\", \"value\": \"Ada\"}}", n + 1))?;
        if !chunk.is_empty() && (chunk.len() == CHUNK_KEYS || size + line.len() > CHUNK_BYTES) {
            send(&mut chunk, n)?;
            size = 0;
        }
        size += line.len();
        chunk.push(e);
        last = n + 1;
    }
    send(&mut chunk, last)?;
    let left_out = if expired > 0 { format!(" ({expired} had expired, left out)") } else { String::new() };
    println!("{app}: {written} keys written to {store}{left_out}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_text_or_base64() {
        let line = |v: &[u8]| serde_json::to_string(&entry("k".into(), v.to_vec(), None)).unwrap();
        assert_eq!(line(b"Ada"), r#"{"key":"k","value":"Ada"}"#);
        assert_eq!(line(&[0, 255]), r#"{"key":"k","base64":"AP8="}"#);
        assert_eq!(shown("a\u{1b}[31m"), "a\u{fffd}[31m");
    }
}
