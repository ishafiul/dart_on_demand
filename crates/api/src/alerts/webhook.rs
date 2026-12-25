//! Messages to webhooks: Slack's and Discord's in their format, any other
//! address as JSON.

use serde_json::{json, Value};
use ureq::http::Uri;

use super::model::AlertDto;

/// What to post to `uri` about `alerts`; `text` says the same for people.
pub fn message(uri: &Uri, text: &str, alerts: &[(&str, &AlertDto)], server: &str) -> Value {
    let host = uri.host().unwrap_or_default().to_ascii_lowercase();
    if host == "hooks.slack.com" {
        let safe = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        return json!({ "text": safe });
    }
    if (host == "discord.com" || host == "discordapp.com") && !uri.path().ends_with("/slack") {
        // Its limit. Nobody is mentioned, whatever an app prints.
        let short: String = text.chars().take(1900).collect();
        return json!({ "content": short, "allowed_mentions": { "parse": [] } });
    }
    let alerts: Vec<Value> = alerts
        .iter()
        .map(|(event, a)| {
            let mut v = serde_json::to_value(a).unwrap_or_default();
            v["event"] = json!(event);
            v
        })
        .collect();
    json!({ "text": text, "server": server, "alerts": alerts })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slack_and_discord_get_their_format() {
        let of = |url: &str| message(&url.parse().unwrap(), "shop <!channel> & @everyone", &[], "https://d.example.com");
        assert_eq!(of("https://hooks.slack.com/services/x"), json!({ "text": "shop &lt;!channel&gt; &amp; @everyone" }));
        assert_eq!(of("https://discord.com/api/webhooks/1/x")["allowed_mentions"], json!({ "parse": [] }));
        assert_eq!(of("https://example.com/")["server"], "https://d.example.com");
    }
}
