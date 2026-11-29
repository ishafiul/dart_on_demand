//! Short human-readable numbers for log lines.

use std::time::Duration;

/// `0.4ms`, `12ms`
pub fn ms(d: Duration) -> String {
    let ms = d.as_secs_f64() * 1000.0;
    if ms < 10.0 {
        format!("{ms:.1}ms")
    } else {
        format!("{ms:.0}ms")
    }
}

/// `14.2MB`
pub fn mb(bytes: u64) -> String {
    format!("{:.1}MB", bytes as f64 / 1024.0 / 1024.0)
}

/// `5s`, `3m07s`, `2h05m`
pub fn dur(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m{:02}s", s / 60, s % 60),
        _ => format!("{}h{:02}m", s / 3600, (s % 3600) / 60),
    }
}

/// A per-second rate: `1234`, `12.3`, `0.33`, `0`
pub fn rate(r: f64) -> String {
    if r >= 100.0 {
        format!("{r:.0}")
    } else if r >= 1.0 {
        format!("{r:.1}")
    } else if r > 0.0 {
        format!("{r:.2}")
    } else {
        "0".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(ms(Duration::from_micros(400)), "0.4ms");
        assert_eq!(ms(Duration::from_millis(66)), "66ms");
        assert_eq!(mb(20 * 1024 * 1024), "20.0MB");
        assert_eq!(dur(Duration::from_secs(187)), "3m07s");
        assert_eq!(dur(Duration::from_secs(7500)), "2h05m");
        assert_eq!(rate(0.0), "0");
        assert_eq!(rate(0.333), "0.33");
        assert_eq!(rate(1234.4), "1234");
    }
}
