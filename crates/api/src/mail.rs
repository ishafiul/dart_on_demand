//! Email: invite links to new users, and invite requests to the admins.
//!
//! Sent over SMTP when `API_SMTP_HOST` is set (Resend: `smtp.resend.com`,
//! user `resend`, the API key as the password); otherwise nothing is sent,
//! and the links are only in the answers, as before. A failed send never
//! fails the request that caused it: the answer says whether it went.
//!
//! | Var | Default | |
//! |---|---|---|
//! | `API_SMTP_HOST` | none | the SMTP server; unset: no email |
//! | `API_SMTP_PORT` | `465` | 465: TLS from the start; others: STARTTLS |
//! | `API_SMTP_USERNAME` | `resend` | |
//! | `API_SMTP_PASSWORD` | none | for Resend, the API key (`re_...`) |
//! | `API_MAIL_FROM` | required with a host | `Dart on Demand <deploy@example.com>`, on a domain the provider verified |
//! | `API_NOTIFY_EMAIL` | every admin | who hears about invite requests, comma-separated |

use std::sync::{Arc, Mutex};
use std::time::Duration;

use lettre::message::{header::ContentType, Mailbox};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

/// The mail settings, from the environment.
#[derive(Clone, Default)]
pub struct MailConfig {
    pub smtp: Option<Smtp>,
    pub from: String,
    /// `API_NOTIFY_EMAIL`; empty: every admin.
    pub notify: Vec<String>,
}

#[derive(Clone)]
pub struct Smtp {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

impl MailConfig {
    pub fn from_env() -> Result<MailConfig, String> {
        let notify = var("API_NOTIFY_EMAIL")
            .map(|v| v.split(',').map(|e| e.trim().to_lowercase()).filter(|e| !e.is_empty()).collect())
            .unwrap_or_default();
        let Some(host) = var("API_SMTP_HOST") else {
            return Ok(MailConfig { smtp: None, from: String::new(), notify });
        };
        let port = match var("API_SMTP_PORT") {
            Some(p) => p.parse().map_err(|_| format!("API_SMTP_PORT={p:?} is not a port"))?,
            None => 465,
        };
        let from = var("API_MAIL_FROM").ok_or("API_SMTP_HOST is set, so API_MAIL_FROM must be too (an address on a domain your provider verified)")?;
        from.parse::<Mailbox>().map_err(|e| format!("API_MAIL_FROM={from:?}: {e}"))?;
        let smtp = Smtp {
            host,
            port,
            username: var("API_SMTP_USERNAME").unwrap_or_else(|| "resend".into()),
            password: var("API_SMTP_PASSWORD").ok_or("API_SMTP_HOST is set, so API_SMTP_PASSWORD must be too")?,
        };
        Ok(MailConfig { smtp: Some(smtp), from, notify })
    }

    /// For the startup log; never the password.
    pub fn describe(&self) -> String {
        match &self.smtp {
            Some(s) => format!("{} via {}:{} as {}", self.from, s.host, s.port, s.username),
            None => "off (API_SMTP_HOST not set): invite links are only shown, not emailed".into(),
        }
    }
}

/// One email.
#[derive(Clone, Debug)]
pub struct Email {
    pub to: String,
    pub subject: String,
    pub text: String,
}

#[derive(Clone)]
pub struct Mailer {
    inner: Arc<Inner>,
}

struct Inner {
    transport: Transport,
    from: Option<Mailbox>,
    notify: Vec<String>,
}

enum Transport {
    Off,
    Smtp(AsyncSmtpTransport<Tokio1Executor>),
    /// Keeps what it would send (tests).
    Memory(Arc<Mutex<Vec<Email>>>),
}

impl Mailer {
    pub fn new(cfg: &MailConfig) -> Result<Mailer, String> {
        let (transport, from) = match &cfg.smtp {
            Some(s) => {
                let builder = if s.port == 465 {
                    AsyncSmtpTransport::<Tokio1Executor>::relay(&s.host)
                } else {
                    AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&s.host)
                }
                .map_err(|e| format!("API_SMTP_HOST={}: {e}", s.host))?;
                let t = builder
                    .port(s.port)
                    .credentials(Credentials::new(s.username.clone(), s.password.clone()))
                    .timeout(Some(Duration::from_secs(20)))
                    .build();
                (Transport::Smtp(t), Some(cfg.from.parse::<Mailbox>().map_err(|e| format!("API_MAIL_FROM: {e}"))?))
            }
            None => (Transport::Off, None),
        };
        Ok(Mailer { inner: Arc::new(Inner { transport, from, notify: cfg.notify.clone() }) })
    }

    /// No email at all (tests, and servers without SMTP).
    pub fn off() -> Mailer {
        Mailer { inner: Arc::new(Inner { transport: Transport::Off, from: None, notify: Vec::new() }) }
    }

    /// Keeps the emails instead of sending them, for tests: read them from
    /// the returned list.
    pub fn memory(notify: Vec<String>) -> (Mailer, Arc<Mutex<Vec<Email>>>) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let inner = Inner { transport: Transport::Memory(sent.clone()), from: None, notify };
        (Mailer { inner: Arc::new(inner) }, sent)
    }

    pub fn enabled(&self) -> bool {
        !matches!(self.inner.transport, Transport::Off)
    }

    /// `API_NOTIFY_EMAIL`, if set.
    pub fn notify(&self) -> &[String] {
        &self.inner.notify
    }

    /// Sends it; Err says why not (or that email is off).
    pub async fn send(&self, email: Email) -> Result<(), String> {
        let (t, from) = match (&self.inner.transport, &self.inner.from) {
            (Transport::Smtp(t), Some(from)) => (t, from),
            (Transport::Memory(sent), _) => {
                sent.lock().unwrap().push(email);
                return Ok(());
            }
            _ => return Err("email is off on this server (API_SMTP_HOST)".into()),
        };
        let to: Mailbox = email.to.parse().map_err(|e| format!("{:?}: {e}", email.to))?;
        let msg = Message::builder()
            .from(from.clone())
            .to(to)
            .subject(&email.subject)
            .header(ContentType::TEXT_PLAIN)
            .body(email.text)
            .map_err(|e| format!("building the email: {e}"))?;
        t.send(msg).await.map(|_| ()).map_err(|e| format!("sending to {}: {e}", email.to))
    }

    /// Sends it and logs the outcome; true if it went.
    pub async fn try_send(&self, email: Email) -> bool {
        if !self.enabled() {
            return false;
        }
        let (to, subject) = (email.to.clone(), email.subject.clone());
        match self.send(email).await {
            Ok(()) => {
                tracing::info!("emailed {to}: {subject}");
                true
            }
            Err(e) => {
                tracing::warn!("email not sent: {e}");
                false
            }
        }
    }
}

/// The email a new user gets, or someone sent a new link.
pub fn invite_email(to: &str, setup_url: &str, public_url: &str, new_account: bool) -> Email {
    let (subject, opening) = if new_account {
        ("Your Dart on Demand account", format!("An account was made for you ({to}) on {public_url}."))
    } else {
        ("Set your Dart on Demand password", format!("Here is a new link to set the password for {to} on {public_url}."))
    };
    let text = format!(
        "{opening}\n\n\
         Set your password here (the link works once, for 7 days):\n{setup_url}\n\n\
         Then sign in to the console at {public_url}, or from a terminal:\n  dod login --api {public_url}\n\n\
         If you didn't expect this, ignore it: nothing happens until the link is used.\n"
    );
    Email { to: to.to_string(), subject: subject.into(), text }
}

/// The email for a forgotten password.
pub fn reset_email(to: &str, link: &str, public_url: &str) -> Email {
    let text = format!(
        "Someone asked for a new password for {to} on {public_url}.\n\n\
         Set it here (the link works once, for an hour):\n{link}\n\n\
         It signs you out everywhere and revokes your API tokens.\n\n\
         If it wasn't you, ignore this: your password stays as it is.\n"
    );
    Email { to: to.to_string(), subject: "Reset your Dart on Demand password".into(), text }
}

/// Sent to a new address, to check that it's theirs.
pub fn confirm_email(to: &str, old: &str, link: &str, public_url: &str) -> Email {
    let text = format!(
        "{old} wants to sign in to {public_url} with this address from now on.\n\n\
         To confirm it's yours, open this link (it works once, for a day):\n{link}\n\n\
         If you didn't expect this, ignore it: nothing changes.\n"
    );
    Email { to: to.to_string(), subject: "Confirm your new email address".into(), text }
}

/// Sent to the old address once it's changed.
pub fn email_changed(to: &str, new: &str, public_url: &str) -> Email {
    let text = format!(
        "Your account on {public_url} now signs in with {new} instead of {to}.\n\n\
         If this wasn't you, ask the server's admin to change it back.\n"
    );
    Email { to: to.to_string(), subject: "Your email address was changed".into(), text }
}

/// The email admins get when someone asks for an invite.
pub fn request_email(to: &str, from: &str, name: Option<&str>, note: Option<&str>, public_url: &str) -> Email {
    let who = match name {
        Some(n) => format!("{n} <{from}>"),
        None => from.to_string(),
    };
    let note = note.map(|n| format!("\nTheir note:\n{n}\n")).unwrap_or_default();
    let add = format!("{public_url}/console/users?invite={}", crate::login::pages::urlencode(from));
    let text = format!(
        "{who} asked for an account on {public_url}.\n{note}\n\
         To let them in, add them in the console; they get an email with a link to set a password:\n{add}\n\n\
         To say no, do nothing.\n"
    );
    Email { to: to.to_string(), subject: format!("Invite request from {from}"), text }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invite_email_has_the_link() {
        let e = invite_email("ada@example.com", "https://d.example.com/setup?code=abc", "https://d.example.com", true);
        assert_eq!(e.to, "ada@example.com");
        assert!(e.text.contains("https://d.example.com/setup?code=abc"));
        assert!(e.text.contains("dod login --api https://d.example.com"));
    }

    #[test]
    fn request_email_says_how_to_add() {
        let e = request_email("me@example.com", "bob@example.com", Some("Bob"), Some("for my side project"), "https://d.example.com");
        assert_eq!(e.subject, "Invite request from bob@example.com");
        assert!(e.text.contains("Bob <bob@example.com>"));
        assert!(e.text.contains("for my side project"));
        assert!(e.text.contains("https://d.example.com/console/users?invite=bob%40example.com"));
    }

    #[test]
    fn off_without_a_host() {
        assert!(!Mailer::off().enabled());
    }
}
