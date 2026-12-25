//! What a listener does when it can't accept a connection.

use std::io::{Error, ErrorKind};
use std::time::{Duration, Instant};

use crate::log::{log, Event};

/// How long to wait before the next try: without it, a node out of file
/// descriptors would use a whole core trying again.
const PAUSE: Duration = Duration::from_millis(50);
/// At most one line in the log per this long.
const LOG_EVERY: Duration = Duration::from_secs(30);

/// The failures of one listener. Logs them now and then, and says how long to
/// wait before trying again.
#[derive(Default)]
pub struct AcceptErrors {
    logged: Option<Instant>,
}

impl AcceptErrors {
    /// `what`: the listener, for the log (`"port 8080"`).
    pub fn pause(&mut self, what: &str, e: &Error) -> Duration {
        // Only that client gave up; the next one may be waiting.
        if matches!(e.kind(), ErrorKind::ConnectionAborted | ErrorKind::ConnectionReset | ErrorKind::Interrupted) {
            return Duration::ZERO;
        }
        if self.due() {
            log(Event::Warn, "-", format!("{what} can't accept connections, trying again: {e}"));
        }
        PAUSE
    }

    fn due(&mut self) -> bool {
        let due = self.logged.is_none_or(|t| t.elapsed() >= LOG_EVERY);
        if due {
            self.logged = Some(Instant::now());
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_when_out_of_files_but_not_for_a_client_that_left() {
        let mut errors = AcceptErrors::default();
        assert_eq!(errors.pause("test", &Error::from_raw_os_error(libc::EMFILE)), PAUSE);
        assert_eq!(errors.pause("test", &Error::from_raw_os_error(libc::ENFILE)), PAUSE);
        assert_eq!(errors.pause("test", &Error::from_raw_os_error(libc::ECONNABORTED)), Duration::ZERO);
    }

    #[test]
    fn logs_once_in_a_while() {
        let mut errors = AcceptErrors::default();
        assert!(errors.due());
        assert!(!errors.due());
        errors.logged = Instant::now().checked_sub(LOG_EVERY);
        assert!(errors.due());
    }
}
