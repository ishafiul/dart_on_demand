//! Logs as other services read them.

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Map, Value};

use super::model::DrainFormat;
use crate::entity::{app_output, request_log};

/// One line, of an app's output or its request log.
pub struct Line {
    /// The app's id, its name in its team, and that team.
    pub app: String,
    pub name: String,
    pub team: String,
    pub node: String,
    /// Unix time in milliseconds.
    pub at: i64,
    /// `out`, `err`, `start`, `crash`, ... or `request`.
    pub kind: String,
    pub text: String,
    /// For a request: what else is known, by OpenTelemetry's names.
    pub more: Map<String, Value>,
}

impl Line {
    pub fn output(r: app_output::Model, name: String, team: String) -> Line {
        Line { app: r.app, name, team, node: r.node, at: r.at, kind: r.kind, text: r.text, more: Map::new() }
    }

    pub fn request(r: request_log::Model, name: String, team: String) -> Line {
        let ms = r.micros as f64 / 1000.0;
        let text = format!("{} {} {} {ms:.1}ms", r.method, r.path, r.status);
        let (path, query) = r.path.split_once('?').map_or((r.path.as_str(), None), |(p, q)| (p, Some(q)));
        let known = [
            ("http.request.method", Some(json!(r.method))),
            ("url.path", Some(json!(path))),
            ("url.query", query.map(|q| json!(q))),
            ("http.response.status_code", Some(json!(r.status))),
            ("server.address", r.host.map(|v| json!(v))),
            ("client.address", r.client_ip.map(|v| json!(v))),
            ("client.geo.country_iso_code", r.country.map(|v| json!(v))),
            ("user_agent.original", r.user_agent.map(|v| json!(v))),
            ("http.request.header.referer", r.referer.map(|v| json!(v))),
            ("network.protocol.version", r.http_version.map(|v| json!(v))),
            ("http.request.body.size", r.request_bytes.map(|v| json!(v))),
            ("http.response.body.size", Some(json!(r.response_bytes))),
            ("dod.duration_ms", Some(json!(ms))),
            ("dod.cpu_ms", r.cpu_micros.map(|v| json!(v as f64 / 1000.0))),
            ("dod.request_id", Some(json!(r.request_id))),
            ("dod.note", (!r.note.is_empty()).then(|| json!(r.note))),
        ];
        let more = known.into_iter().filter_map(|(k, v)| Some((k.to_string(), v?))).collect();
        Line { app: r.app, name, team, node: r.node, at: r.at, kind: "request".into(), text, more }
    }

    /// Its level, with OpenTelemetry's number for it.
    fn level(&self) -> (&'static str, u8) {
        let failed = self.more.get("http.response.status_code").and_then(Value::as_i64).is_some_and(|s| s >= 500);
        match self.kind.as_str() {
            "err" | "crash" => ("ERROR", 17),
            "limit" | "warn" => ("WARN", 13),
            _ if failed => ("ERROR", 17),
            _ => ("INFO", 9),
        }
    }

    /// About how many bytes it takes.
    pub fn size(&self) -> usize {
        400 + self.text.len() + if self.more.is_empty() { 0 } else { 900 + self.text.len() }
    }
}

pub fn write(format: DrainFormat, lines: &[Line]) -> String {
    match format {
        DrainFormat::Otlp => otlp(lines),
        DrainFormat::Json => Value::Array(lines.iter().map(plain).collect()),
    }
    .to_string()
}

fn plain(l: &Line) -> Value {
    let time = DateTime::<Utc>::from_timestamp_millis(l.at).unwrap_or_default().to_rfc3339_opts(SecondsFormat::Millis, true);
    let mut v = json!({
        "time": time, "level": l.level().0.to_lowercase(), "message": l.text, "kind": l.kind,
        "app": l.name, "app_id": l.app, "team": l.team, "node": l.node,
    });
    if !l.more.is_empty() {
        v["request"] = l.more.iter().map(|(k, v)| (k.clone(), v.clone())).collect::<Map<_, _>>().into();
    }
    v
}

fn attribute(key: &str, v: &Value) -> Value {
    let value = match v {
        // 64-bit integers are text in OTLP's JSON.
        Value::Number(n) if n.is_i64() || n.is_u64() => json!({ "intValue": n.to_string() }),
        Value::Number(n) => json!({ "doubleValue": n }),
        Value::String(s) => json!({ "stringValue": s }),
        other => json!({ "stringValue": other.to_string() }),
    };
    json!({ "key": key, "value": value })
}

fn otlp(lines: &[Line]) -> Value {
    // One resource per app and node, in the order they first come.
    let mut resources: Vec<(&Line, Vec<Value>)> = Vec::new();
    for l in lines {
        let (level, number) = l.level();
        let mut attributes = vec![attribute("dod.kind", &json!(l.kind))];
        attributes.extend(l.more.iter().map(|(k, v)| attribute(k, v)));
        let time = (i128::from(l.at) * 1_000_000).to_string();
        let record = json!({
            "timeUnixNano": time, "observedTimeUnixNano": time, "severityNumber": number, "severityText": level,
            "body": { "stringValue": l.text }, "attributes": attributes,
        });
        match resources.iter_mut().find(|(r, _)| r.app == l.app && r.node == l.node) {
            Some((_, records)) => records.push(record),
            None => resources.push((l, vec![record])),
        }
    }
    let resources: Vec<Value> = resources
        .into_iter()
        .map(|(l, records)| {
            let of = [("service.name", &l.name), ("service.namespace", &l.team), ("host.name", &l.node), ("dod.app_id", &l.app)];
            let attributes: Vec<Value> = of.iter().map(|(k, v)| attribute(k, &json!(v))).collect();
            json!({ "resource": { "attributes": attributes }, "scopeLogs": [{ "scope": { "name": "dod" }, "logRecords": records }] })
        })
        .collect();
    json!({ "resourceLogs": resources })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(kind: &str, text: &str, status: Option<i64>) -> Line {
        let more = status.map(|s| Map::from_iter([("http.response.status_code".to_string(), json!(s))])).unwrap_or_default();
        Line {
            app: "shop-k3f9x2".into(),
            name: "shop".into(),
            team: "acme".into(),
            node: "eu-1".into(),
            at: 1_767_225_600_123,
            kind: kind.into(),
            text: text.into(),
            more,
        }
    }

    #[test]
    fn writes_otlp() {
        let v: Value = serde_json::from_str(&write(DrainFormat::Otlp, &[line("out", "hi", None), line("request", "GET / 503", Some(503))])).unwrap();
        assert_eq!(v["resourceLogs"].as_array().unwrap().len(), 1, "one app on one node");
        let r = &v["resourceLogs"][0];
        assert_eq!(r["resource"]["attributes"][0], json!({ "key": "service.name", "value": { "stringValue": "shop" } }));
        let records = r["scopeLogs"][0]["logRecords"].as_array().unwrap();
        assert_eq!((&records[0]["timeUnixNano"], &records[0]["severityNumber"]), (&json!("1767225600123000000"), &json!(9)));
        assert_eq!(records[0]["body"]["stringValue"], "hi");
        assert_eq!(records[1]["severityText"], "ERROR", "a 503");
        assert_eq!(records[1]["attributes"][1]["value"], json!({ "intValue": "503" }));
    }

    #[test]
    fn writes_json() {
        let v: Value = serde_json::from_str(&write(DrainFormat::Json, &[line("crash", "bye", None)])).unwrap();
        let want = json!([{ "time": "2026-01-01T00:00:00.123Z", "level": "error", "message": "bye", "kind": "crash",
            "app": "shop", "app_id": "shop-k3f9x2", "team": "acme", "node": "eu-1" }]);
        assert_eq!(v, want);
    }
}
