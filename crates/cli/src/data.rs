//! `dod kv`, `dod queue` and `dod cron`: an app's data and jobs, read and
//! changed from outside it.

use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;

use crate::remote::{Client, CronJob, CronRun, KvEntry, KvStores, Queues};
use crate::{app_name, browser, mb, print_json, CronCmd, KvCmd, MessagesArg, QueueCmd};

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
pub fn printed(r: std::io::Result<()>) -> Result<(), String> {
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
pub fn shown(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { '\u{fffd}' } else { c }).collect()
}

pub fn read_input(file: Option<&Path>) -> Result<Box<dyn BufRead>, String> {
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
        KvCmd::List { store: None, app, json, .. } => {
            let app = app_name(app)?;
            if json {
                return print_json(&c.kv(&app)?);
            }
            let o: KvStores = c.kv(&app)?;
            if o.stores.is_empty() {
                println!("{app} has no key-value stores: declare one in its settings as [[kv]]");
            }
            for s in &o.stores {
                let gone = if s.declared { "" } else { "  (not in its settings any more)" };
                println!("{:<24} {:>8} keys {:>10} {:>8} writes this month{gone}", s.binding, s.keys, mb(s.bytes), s.writes);
            }
        }
        KvCmd::List { store: Some(store), prefix, app, json } => {
            let app = app_name(app)?;
            let mut out = std::io::stdout().lock();
            let mut cursor = None;
            loop {
                let page = c.kv_keys(&app, &store, prefix.as_deref(), cursor.as_deref()).map_err(allowed)?;
                for k in &page.keys {
                    printed(match json {
                        true => writeln!(out, "{}", k.json),
                        false => writeln!(out, "{:<48} {:>9} bytes  {}", shown(&k.name), k.size, when(k.expires_at)),
                    })?;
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

/// A time in ms as this computer's clock has it: `12-25 18:36:51`.
fn local(ms: u64) -> String {
    chrono::DateTime::from_timestamp_millis(ms as i64).unwrap_or_default().with_timezone(&chrono::Local).format("%m-%d %H:%M:%S").to_string()
}

/// The same time where the job's schedule has it; empty without a zone.
fn in_zone(ms: u64, zone: Option<&str>) -> String {
    let at = chrono::DateTime::from_timestamp_millis(ms as i64).unwrap_or_default();
    let there = zone.and_then(|z| store::cron::zone(z).ok()).map(|z| at.with_timezone(&z).format("%m-%d %H:%M").to_string());
    there.map(|t| format!(" here, {t} there")).unwrap_or_default()
}

fn went(r: &CronRun) -> String {
    let mut s = format!("{}  {} in {:.1}s", local(r.started_at), if r.error.is_none() { "ok" } else { "failed" }, r.took_ms as f64 / 1000.0);
    if r.attempt > 1 {
        s.push_str(&format!(", try {}", r.attempt));
    }
    if r.manual {
        s.push_str(", started by hand");
    }
    if let Some(e) = &r.error {
        s.push_str(&format!(": {}", shown(e)));
    }
    s
}

pub fn cron(c: &Client, cmd: CronCmd) -> Result<(), String> {
    match cmd {
        CronCmd::List { app, out } => {
            let app = app_name(app)?;
            if out.json {
                return print_json(&c.cron_jobs(&app)?);
            }
            let jobs: Vec<CronJob> = c.cron_jobs(&app)?;
            if jobs.is_empty() {
                println!("{app} has no cron jobs: declare one in its settings as [[cron]] (a preview's don't run)");
            }
            for j in &jobs {
                let next = match j.next_run {
                    Some(at) if at as i64 <= chrono::Utc::now().timestamp_millis() => "running or due".into(),
                    Some(at) => format!("next {}{}", local(at), in_zone(at, j.timezone.as_deref())),
                    None => "paused".into(),
                };
                let paused = if j.paused && j.next_run.is_some() { ", paused" } else { "" };
                println!("{:<24} {:<16} {:<4} {next}{paused}", j.name, j.schedule, j.timezone.as_deref().unwrap_or("UTC"));
                println!("    {}", j.last_run.as_ref().map_or("no runs yet".into(), |r| format!("last {}", went(r))));
            }
        }
        CronCmd::Runs { job, app, out } => {
            let app = app_name(app)?;
            if out.json {
                return print_json(&c.cron_runs(&app, &job)?);
            }
            let runs: Vec<CronRun> = c.cron_runs(&app, &job)?;
            if runs.is_empty() {
                println!("{job} hasn't run yet");
            }
            for r in &runs {
                println!("{}", went(r));
            }
        }
        CronCmd::Run { job, app } => {
            let app = app_name(app)?;
            c.run_cron(&app, &job).map_err(allowed)?;
            println!("{app}: {job} is started; see how it goes with `dod cron runs {job}`");
        }
        CronCmd::Pause { job, app } => {
            let app = app_name(app)?;
            c.pause_cron(&app, &job, true).map_err(allowed)?;
            println!("{app}: {job} is paused; it won't run until `dod cron resume {job}`");
        }
        CronCmd::Resume { job, app } => {
            let app = app_name(app)?;
            c.pause_cron(&app, &job, false).map_err(allowed)?;
            println!("{app}: {job} is back on its schedule");
        }
    }
    Ok(())
}

fn messages(n: u64) -> String {
    format!("{n} message{}", if n == 1 { "" } else { "s" })
}

pub fn queue(c: &Client, cmd: QueueCmd) -> Result<(), String> {
    // A queue's id is made from its name.
    let id = |name: &str| store::queue::cell_id(name);
    let named = |queue: &str, e: String| allowed(e).replace(&id(queue), queue);
    match cmd {
        QueueCmd::List { app, out } => {
            let app = app_name(app)?;
            if out.json {
                return print_json(&c.queues(&app)?);
            }
            let o: Queues = c.queues(&app)?;
            if o.queues.is_empty() {
                println!("{app} has no queues: declare one in its settings as [[queue]]");
            }
            for q in &o.queues {
                let mut notes = Vec::new();
                if q.dead_letters > 0 {
                    notes.push(format!("{} dead letter{}", q.dead_letters, if q.dead_letters == 1 { "" } else { "s" }));
                }
                if q.paused {
                    notes.push("paused".into());
                }
                if !q.declared {
                    notes.push("not in its settings any more".into());
                }
                let name = q.name.as_deref().unwrap_or(&q.id);
                let line = format!("{name:<24} {:>6} due {:>6} later {:>7} sent this month  {}", q.due, q.later, q.sent, notes.join(", "));
                println!("{}", line.trim_end());
            }
        }
        QueueCmd::Messages { queue, lines, app, json } => {
            let app = app_name(app)?;
            let mut out = std::io::stdout().lock();
            let (mut left, mut cursor) = (lines, None);
            while left > 0 {
                let page = c.queue_messages(&app, &id(&queue), cursor.as_deref(), left.min(100)).map_err(|e| named(&queue, e))?;
                for m in &page.messages {
                    if json {
                        printed(writeln!(out, "{}", m.json))?;
                        continue;
                    }
                    let due = if m.due_at as i64 <= chrono::Utc::now().timestamp_millis() { "now".into() } else { local(m.due_at) };
                    let failed = if m.tries > 0 { format!("  failed {} times", m.tries) } else { String::new() };
                    printed(writeln!(out, "{}  due {due}{failed}", m.id))?;
                    if let Some(f) = &m.from {
                        printed(writeln!(out, "    dead letter from {}: {}", shown(&f.queue), shown(&f.error)))?;
                    }
                    printed(writeln!(out, "    {}{}", shown(&m.body), if m.truncated { "…" } else { "" }))?;
                }
                left -= page.messages.len().min(left);
                cursor = page.cursor;
                if cursor.is_none() {
                    break;
                }
            }
            if left == lines && !json {
                println!("nothing waits in {queue}");
            }
        }
        QueueCmd::Send { queue, message, delay, app } => {
            let app = app_name(app)?;
            let sent = c.send_message(&app, &id(&queue), &message, delay).map_err(|e| named(&queue, e))?;
            println!("{app}: sent to {queue} as {}", sent.id);
        }
        QueueCmd::Retry(m) => change_messages(c, m, "retry", "will be tried again")?,
        QueueCmd::Delete(m) => change_messages(c, m, "delete", "deleted")?,
        QueueCmd::Pause { queue, app } => {
            let app = app_name(app)?;
            c.pause_queue(&app, &id(&queue), true).map_err(|e| named(&queue, e))?;
            println!("{app}: {queue} is paused; messages wait until `dod queue resume {queue}`");
        }
        QueueCmd::Resume { queue, app } => {
            let app = app_name(app)?;
            c.pause_queue(&app, &id(&queue), false).map_err(|e| named(&queue, e))?;
            println!("{app}: {queue} hands out its messages again");
        }
    }
    Ok(())
}

fn change_messages(c: &Client, m: MessagesArg, how: &str, done: &str) -> Result<(), String> {
    let app = app_name(m.app)?;
    let id = store::queue::cell_id(&m.queue);
    let r = c.change_messages(&app, &id, how, &m.ids, m.all).map_err(|e| allowed(e).replace(&id, &m.queue))?;
    println!("{app}: {} of {} {done}", messages(r.changed), m.queue);
    let left = (m.ids.len() as u64).saturating_sub(r.changed);
    if left > 0 {
        println!("{} left alone: handled since, or being handled right now", messages(left));
    }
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
