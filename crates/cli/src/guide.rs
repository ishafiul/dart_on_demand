//! The documentation, inside the binary, for `dod mcp`'s `guide` tool: the
//! skill in `skills/dart-on-demand` and the pages of `docs/`. So an assistant
//! reads what fits this version, also offline and without the skill installed.

pub struct Topic {
    pub name: &'static str,
    pub about: &'static str,
    text: &'static str,
}

macro_rules! topics {
    ($($name:literal $file:literal $about:literal)*) => {
        &[$(Topic { name: $name, about: $about, text: include_str!(concat!("../../../", $file)) }),*]
    };
}

pub const TOPICS: &[Topic] = topics! {
    "start" "skills/dart-on-demand/SKILL.md" "how it works, and which topic to read"
    "setup" "skills/dart-on-demand/references/setup.md" "install dod, set the server, sign in, CI"
    "new-app" "skills/dart-on-demand/references/new-app.md" "make an app or a site"
    "convert" "skills/dart-on-demand/references/convert.md" "bring an existing app"
    "features" "skills/dart-on-demand/references/features.md" "all features in short, with code"
    "app-toml" "skills/dart-on-demand/references/app-toml.md" "an app's settings"
    "commands" "skills/dart-on-demand/references/commands.md" "every command and tool"
    "troubleshooting" "skills/dart-on-demand/references/troubleshooting.md" "when something fails"
    "ai" "docs/ai.md" "in depth: this MCP server and the skill"
    "apps" "docs/apps.md" "in depth: frameworks and native libraries"
    "deploying" "docs/deploying.md" "in depth: deploys, versions, domains"
    "github" "docs/github.md" "in depth: deploy from a GitHub repository"
    "previews" "docs/previews.md" "in depth: previews, GitHub action"
    "static-files" "docs/static-files.md" "in depth: static sites, headers, redirects"
    "secrets" "docs/secrets.md" "in depth: env and secrets"
    "kv" "docs/kv.md" "in depth: key-value stores"
    "durable-objects" "docs/durable-objects.md" "in depth: objects, alarms, WebSockets"
    "cron" "docs/cron.md" "in depth: cron jobs, Serverpod future calls"
    "queues" "docs/queues.md" "in depth: queues"
    "postgres" "docs/postgres.md" "in depth: the Postgres pool"
    "isolation" "docs/isolation.md" "in depth: sandbox, limits, copies, firewall"
    "logs" "docs/logs.md" "in depth: logs"
    "accounts" "docs/accounts.md" "in depth: people, teams, tokens, quotas"
    "install" "docs/install.md" "in depth: running a server"
    "settings" "docs/settings.md" "in depth: a server's settings"
    "alerts" "docs/alerts.md" "in depth: alerts"
    "metrics" "docs/metrics.md" "in depth: metrics"
    "log-drains" "docs/log-drains.md" "in depth: sending logs on"
};

pub fn text(topic: &str) -> Option<&'static str> {
    TOPICS.iter().find(|t| t.name == topic).map(|t| t.text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Pages for people who work on Dart on Demand, not with it.
    const NOT_HERE: [&str; 3] = ["README", "development", "performance"];

    #[test]
    fn has_every_page() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for dir in ["docs", "skills/dart-on-demand/references"] {
            for f in std::fs::read_dir(root.join(dir)).unwrap() {
                let f = f.unwrap().path();
                let name = f.file_stem().unwrap().to_str().unwrap().to_string();
                if f.extension().is_some_and(|e| e == "md") && !NOT_HERE.contains(&name.as_str()) {
                    assert!(text(&name).is_some(), "{} isn't a topic", f.display());
                }
            }
        }
    }

    #[test]
    fn the_skill_has_every_command() {
        use clap::CommandFactory;
        fn walk(c: &clap::Command, path: &str, page: &str) {
            for s in c.get_subcommands().filter(|s| s.get_name() != "help") {
                let path = format!("{path} {}", s.get_name());
                match s.has_subcommands() {
                    true => walk(s, &path, page),
                    false => assert!(
                        page.contains(&format!("`{path}`")) || page.contains(&format!("`{path} ")),
                        "{path} isn't in the skill's commands.md"
                    ),
                }
            }
        }
        walk(&crate::Cli::command(), "dod", text("commands").unwrap());
    }

    #[test]
    fn settings_in_the_skill_are_ones_a_deploy_takes() {
        let mut seen = 0;
        for t in &TOPICS[..8] {
            for block in t.text.split("```toml\n").skip(1) {
                let toml = block.split("```").next().unwrap();
                if let Err(e) = store::settings::parse_settings(toml, &store::settings::Limits::default()) {
                    panic!("{}: {e}\n{toml}", t.name);
                }
                seen += 1;
            }
        }
        assert!(seen > 5);
    }
}
