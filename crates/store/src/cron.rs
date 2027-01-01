//! Cron schedules: when a `[[cron]]` job runs. Pure functions of the
//! expression and a time; the node's alarms do the waking.
//!
//! The usual five fields, in UTC or the job's own time zone, to the minute:
//!
//! ```text
//! ┌ minute 0-59
//! │ ┌ hour 0-23
//! │ │ ┌ day of the month 1-31
//! │ │ │ ┌ month 1-12 or JAN-DEC
//! │ │ │ │ ┌ day of the week 0-7 or SUN-SAT (0 and 7 are Sunday, 1 is Monday)
//! 0 8 * * MON-FRI
//! ```
//!
//! Each takes `*`, a value, a range `a-b`, a list `a,b` and a step `/n`. As in
//! crontab, when both day fields are restricted a day matching either runs
//! it, and a field starting with `*` isn't restricted.
//!
//! Where clocks change, a time of day that is skipped runs once, when the
//! clock jumps, and one that comes twice runs the first time only. A schedule
//! for every hour (`*/10 * * * *`) just goes on through both.
//!
//! Also what a job's cell holds (binding [`CRON`](crate::kv::CRON), see
//! [`crate::kv`]), besides its alarm: the next run. The runtime writes it; the
//! deploy service reads it to show an app's jobs in the console.

use chrono::offset::LocalResult;
use chrono::{DateTime, Offset, TimeZone};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

/// Where a cell keeps its [`Owed`].
pub const OWED: &[u8] = b"owed";
/// Where it keeps its [`LastRun`].
pub const LAST: &[u8] = b"last";
/// Where it keeps the last [`RUNS_KEPT`] of them, by [`run_key`].
pub const RUNS: &str = "run/";
pub const RUNS_KEPT: usize = 20;
/// There while the job is paused from outside the app.
pub const PAUSED: &[u8] = b"paused";

/// Where the run that started at `started` is kept: in the order of time.
pub fn run_key(started: u64) -> String {
    format!("{RUNS}{started:015}")
}

/// A failed run to try again.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Owed {
    /// The run's own time.
    pub at: u64,
    /// The alarm set for the retry: any other alarm is not this retry.
    pub due: u64,
    /// Times it was tried.
    pub tried: u32,
    /// Somebody asked for it, not the schedule or the app.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manual: bool,
}

/// The last attempt at a run, times in ms.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct LastRun {
    /// The run's own time.
    pub at: u64,
    pub started: u64,
    pub took: u64,
    /// 1 for the first.
    pub attempt: u32,
    /// Why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// As in [`Owed`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manual: bool,
}

/// The id of the cell of the job called `name`.
pub fn cell_id(name: &str) -> String {
    crate::kv::id_from_name(crate::kv::CRON, name)
}

const MINUTE: i64 = 60_000;
const DAY: i64 = 1440;
/// How far back the clock may be set at once, in minutes.
const SET_BACK: i64 = 180;
const ALL_HOURS: u64 = (1 << 24) - 1;
/// The calendar repeats every 400 years: a schedule with no match in that
/// many days never runs.
const CYCLE_DAYS: i64 = 146_097;

const MONTHS: &[&str] = &["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const WEEKDAYS: &[&str] = &["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

struct Field {
    name: &'static str,
    min: u32,
    max: u32,
    /// Names for the values from `min` up.
    names: &'static [&'static str],
}

const FIELDS: [Field; 5] = [
    Field { name: "minute", min: 0, max: 59, names: &[] },
    Field { name: "hour", min: 0, max: 23, names: &[] },
    Field { name: "day of the month", min: 1, max: 31, names: &[] },
    Field { name: "month", min: 1, max: 12, names: MONTHS },
    Field { name: "day of the week", min: 0, max: 7, names: WEEKDAYS },
];

/// A parsed schedule: bit `v` of a field is set when value `v` matches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schedule {
    text: String,
    minutes: u64,
    hours: u64,
    days: u64,
    months: u64,
    /// Sunday is bit 0.
    weekdays: u64,
    /// Both day fields are restricted: either one is enough.
    either_day: bool,
    /// Whose clock the fields are for.
    zone: Tz,
}

/// The time zone called `name`, like `Europe/Berlin`.
pub fn zone(name: &str) -> Result<Tz, String> {
    name.parse().map_err(|_| format!("{name:?} is no time zone: use a name like \"Europe/Berlin\" or \"America/New_York\""))
}

impl Schedule {
    pub fn parse(text: &str) -> Result<Schedule, String> {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let fail = |e: String| format!("schedule {text:?}: {e}");
        let parts: Vec<&str> = text.split(' ').filter(|p| !p.is_empty()).collect();
        if parts.len() != 5 {
            return Err(fail(format!("needs 5 fields (minute, hour, day of the month, month, day of the week), has {}", parts.len())));
        }
        let mut bits = [0u64; 5];
        for (i, f) in FIELDS.iter().enumerate() {
            bits[i] = field(parts[i], f).map_err(fail)?;
        }
        let s = Schedule {
            minutes: bits[0],
            hours: bits[1],
            days: bits[2],
            months: bits[3],
            weekdays: (bits[4] | bits[4] >> 7) & 0x7f,
            either_day: !parts[2].starts_with('*') && !parts[4].starts_with('*'),
            text: text.clone(),
            zone: Tz::UTC,
        };
        if s.next_after(0).is_none() {
            return Err(fail("never runs: no month has that day".into()));
        }
        Ok(s)
    }

    /// The same schedule by the clock of `zone`.
    pub fn in_zone(self, zone: Tz) -> Schedule {
        Schedule { zone, ..self }
    }

    /// As written, with single spaces.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether the minute `at` (ms since the epoch) falls in is a run.
    pub fn matches(&self, at: u64) -> bool {
        let minute = (at as i64).div_euclid(MINUTE);
        if self.zone != Tz::UTC {
            let start = (minute * MINUTE) as u64;
            return self.next_after(start.saturating_sub(1)) == Some(start);
        }
        let time = minute.rem_euclid(DAY);
        self.on_day(minute.div_euclid(DAY)) && self.hours >> (time / 60) & 1 == 1 && self.minutes >> (time % 60) & 1 == 1
    }

    /// The first run strictly after `after`, both in ms since the epoch.
    pub fn next_after(&self, after: u64) -> Option<u64> {
        let from = (after as i64).div_euclid(MINUTE) + 1;
        match self.zone {
            Tz::UTC => self.minutes_from(from).next().map(|m| (m * MINUTE) as u64),
            zone => self.next_in(zone, from).map(|m| (m * MINUTE) as u64),
        }
    }

    /// The minutes the fields match, from `from` on, all since the epoch.
    fn minutes_from(&self, from: i64) -> impl Iterator<Item = i64> + '_ {
        let today = from.div_euclid(DAY);
        (today..=today + CYCLE_DAYS).filter(|day| self.on_day(*day)).flat_map(move |day| {
            let start = if day == today { from.rem_euclid(DAY) } else { 0 };
            let fits = |t: &i64| self.hours >> (t / 60) & 1 == 1 && self.minutes >> (t % 60) & 1 == 1;
            (start..DAY).filter(fits).map(move |t| day * DAY + t)
        })
    }

    /// The first run from the UTC minute `from` on, by the clock of `zone`.
    fn next_in(&self, zone: Tz, from: i64) -> Option<i64> {
        let every_hour = self.hours == ALL_HOURS;
        let mut best: Option<i64> = None;
        // From before the clock was last set back: what it shows comes again.
        for local in self.minutes_from(shown(zone, from) - SET_BACK) {
            let (first, second) = match utc(zone, local) {
                LocalResult::Single(at) => (at, None),
                LocalResult::Ambiguous(a, b) => (a, Some(b)),
                // It runs at the end of the gap anyway.
                LocalResult::None if every_hour => continue,
                LocalResult::None => ((local + 1..=local + DAY).find_map(|l| utc(zone, l).earliest())?, None),
            };
            // `first` only grows from here, so nothing sooner comes.
            if best.is_some_and(|b| b <= first) {
                break;
            }
            let run = [Some(first), second.filter(|_| every_hour)].into_iter().flatten().find(|at| *at >= from);
            best = best.into_iter().chain(run).min();
        }
        best
    }

    /// `day`: days since 1970-01-01, a Thursday.
    fn on_day(&self, day: i64) -> bool {
        let (month, date) = month_and_date(day);
        let date = self.days >> date & 1 == 1;
        let weekday = self.weekdays >> (day + 4).rem_euclid(7) & 1 == 1;
        self.months >> month & 1 == 1 && if self.either_day { date || weekday } else { date && weekday }
    }
}

/// What the clock of `zone` shows at the UTC minute `at`, as minutes since the
/// epoch on that clock.
fn shown(zone: Tz, at: i64) -> i64 {
    let time = DateTime::from_timestamp(at * 60, 0).unwrap_or_default().naive_utc();
    at + i64::from(zone.offset_from_utc_datetime(&time).fix().local_minus_utc()).div_euclid(60)
}

/// When that clock shows `local`, as UTC minutes.
fn utc(zone: Tz, local: i64) -> LocalResult<i64> {
    let time = DateTime::from_timestamp(local * 60, 0).unwrap_or_default().naive_utc();
    zone.offset_from_local_datetime(&time).map(|o| local - i64::from(o.fix().local_minus_utc()).div_euclid(60))
}

fn field(text: &str, f: &Field) -> Result<u64, String> {
    let mut bits = 0;
    for item in text.split(',') {
        let (range, step) = match item.split_once('/') {
            Some((r, s)) => {
                let step = number(s).filter(|s| (1..=f.max - f.min).contains(s));
                (r, Some(step.ok_or_else(|| format!("{}: {item:?} needs a step from 1 to {}", f.name, f.max - f.min))?))
            }
            None => (item, None),
        };
        let (from, to) = if range == "*" {
            (f.min, f.max)
        } else if let Some((a, b)) = range.split_once('-') {
            let (a, mut b) = (value(a, f)?, value(b, f)?);
            // FRI-SUN: Sunday also ends the week.
            if f.names == WEEKDAYS && b == 0 && a > 0 {
                b = 7;
            }
            (a, b)
        } else {
            let v = value(range, f)?;
            (v, if step.is_some() { f.max } else { v })
        };
        if from > to {
            return Err(format!("{}: the range {range:?} runs backwards", f.name));
        }
        for v in (from..=to).step_by(step.unwrap_or(1) as usize) {
            bits |= 1 << v;
        }
    }
    Ok(bits)
}

fn value(text: &str, f: &Field) -> Result<u32, String> {
    let named = f.names.iter().position(|n| n.eq_ignore_ascii_case(text)).map(|i| i as u32 + f.min);
    named
        .or_else(|| number(text))
        .filter(|v| (f.min..=f.max).contains(v))
        .ok_or_else(|| format!("{}: {text:?} is not from {} to {}", f.name, f.min, f.max))
}

/// Digits only (`parse` alone would take `+5`).
fn number(text: &str) -> Option<u32> {
    text.bytes().all(|b| b.is_ascii_digit()).then(|| text.parse().ok()).flatten()
}

/// The month and date of a day since 1970-01-01 (Howard Hinnant's algorithm).
fn month_and_date(day: i64) -> (u32, u32) {
    let doe = (day + 719_468).rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    (if mp < 10 { mp + 3 } else { mp - 9 } as u32, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 3_600_000;
    /// 2027-01-01 00:00 UTC, a Friday.
    const FRIDAY: u64 = 1_798_761_600_000;

    fn runs(text: &str, after: u64, n: usize) -> Vec<u64> {
        let s = Schedule::parse(text).unwrap();
        let mut at = after;
        (0..n)
            .map(|_| {
                at = s.next_after(at).unwrap();
                assert!(s.matches(at), "{text} at {at}");
                (at - FRIDAY) / 60_000
            })
            .collect()
    }

    #[test]
    fn next_runs() {
        assert_eq!(runs("* * * * *", FRIDAY, 2), [1, 2]);
        assert_eq!(runs("*/15 * * * *", FRIDAY + 1, 3), [15, 30, 45]);
        assert_eq!(runs("50/5 0 * * *", FRIDAY, 3), [50, 55, 1490]);
        assert_eq!(runs("0 8,20 * * *", FRIDAY, 3), [480, 1200, 1920]);
        assert_eq!(runs("30 1-3 * * *", FRIDAY, 3), [90, 150, 210]);
        assert_eq!(runs("0 0 1 mar *", FRIDAY, 1), [59 * 1440]);
        // Strictly after: a run's own time gives the one after it.
        assert_eq!(runs("0 0 * * *", FRIDAY, 1), [1440]);
        assert_eq!(runs("0 0 * * *", FRIDAY - 1, 1), [0]);
    }

    #[test]
    fn weekdays_are_crontabs() {
        // 1 is Monday; 0 and 7 are Sunday.
        assert_eq!(runs("0 0 * * 1", FRIDAY, 1), [3 * 1440]);
        assert_eq!(runs("0 0 * * 0", FRIDAY, 1), [2 * 1440]);
        assert_eq!(Schedule::parse("0 0 * * 7").unwrap().weekdays, Schedule::parse("0 0 * * SUN").unwrap().weekdays);
        assert_eq!(runs("0 0 * * MON-FRI", FRIDAY, 3), [3 * 1440, 4 * 1440, 5 * 1440]);
        assert_eq!(runs("0 0 * * fri-sun", FRIDAY, 3), [1440, 2 * 1440, 7 * 1440]);
    }

    #[test]
    fn two_day_fields_match_either() {
        // The 5th (a Tuesday) or a Monday.
        assert_eq!(runs("0 0 5 * MON", FRIDAY, 3), [3 * 1440, 4 * 1440, 10 * 1440]);
        // `*/2` starts with `*`, so both must match: odd dates that are Mondays.
        assert_eq!(runs("0 0 */2 * MON", FRIDAY, 1), [10 * 1440]);
    }

    #[test]
    fn leap_days() {
        let s = Schedule::parse("0 0 29 2 *").unwrap();
        assert_eq!(s.next_after(FRIDAY), Some(1_835_395_200_000), "2028-02-29");
        // 2100 is not a leap year: from 2096 the next one is 2104.
        let y2096 = s.next_after(3_981_225_600_000).unwrap();
        assert_eq!((s.next_after(y2096).unwrap() - y2096) / (24 * HOUR), 2921);
    }

    /// The first `n` runs after `after`, as UTC times.
    fn times(text: &str, name: &str, after: &str, n: usize) -> Vec<String> {
        let s = Schedule::parse(text).unwrap().in_zone(zone(name).unwrap());
        let mut at = format!("{after}:00Z").parse::<DateTime<chrono::Utc>>().unwrap().timestamp_millis() as u64;
        (0..n)
            .map(|_| {
                at = s.next_after(at).unwrap();
                assert!(s.matches(at) && s.matches(at + 59_999), "{text} at {at}");
                DateTime::from_timestamp_millis(at as i64).unwrap().format("%m-%dT%H:%M").to_string()
            })
            .collect()
    }

    #[test]
    fn a_zone_moves_with_its_clock() {
        // 8:00 in Berlin: UTC+1, then UTC+2 from 2027-03-28.
        assert_eq!(times("0 8 * * *", "Europe/Berlin", "2027-03-26T08:00", 3), ["03-27T07:00", "03-28T06:00", "03-29T06:00"]);
        assert_eq!(times("30 0 * * MON", "Asia/Kolkata", "2027-01-01T00:00", 2), ["01-03T19:00", "01-10T19:00"]);
        assert_eq!(times("0 20 31 12 *", "America/New_York", "2027-01-01T00:59", 2), ["01-01T01:00", "01-01T01:00"]);
        let s = Schedule::parse("0 8 * * *").unwrap();
        assert!(s.clone().in_zone(Tz::UTC) == s);
        assert!(!s.in_zone(zone("Europe/Berlin").unwrap()).matches(FRIDAY + 8 * HOUR));
        for bad in ["", "Berlin", "europe/berlin", "+02:00", "Europe/Berlin "] {
            assert!(zone(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_skipped_time_runs_once() {
        // Berlin goes from 2:00 to 3:00 on 2027-03-28, at 1:00 UTC.
        assert_eq!(times("30 2 * * *", "Europe/Berlin", "2027-03-27T00:00", 3), ["03-27T01:30", "03-28T01:00", "03-29T00:30"]);
        assert_eq!(times("*/20 2 * * *", "Europe/Berlin", "2027-03-27T02:00", 2), ["03-28T01:00", "03-29T00:00"], "not three times");
        assert_eq!(times("0 2,3 * * *", "Europe/Berlin", "2027-03-27T12:00", 2), ["03-28T01:00", "03-29T00:00"], "both are then");
        assert_eq!(times("*/30 * * * *", "Europe/Berlin", "2027-03-28T00:00", 3), ["03-28T00:30", "03-28T01:00", "03-28T01:30"]);
    }

    #[test]
    fn a_time_that_comes_twice_runs_once() {
        // Berlin goes from 3:00 back to 2:00 on 2027-10-31, at 1:00 UTC.
        assert_eq!(times("30 2 * * *", "Europe/Berlin", "2027-10-30T12:00", 2), ["10-31T00:30", "11-01T01:30"]);
        assert_eq!(times("30 2 * * *", "Europe/Berlin", "2027-10-31T00:45", 1), ["11-01T01:30"]);
        assert_eq!(times("0 */2 * * *", "Europe/Berlin", "2027-10-30T23:00", 2), ["10-31T00:00", "10-31T03:00"]);
        // Every hour means every hour.
        assert_eq!(
            times("*/30 * * * *", "Europe/Berlin", "2027-10-30T23:30", 6),
            ["10-31T00:00", "10-31T00:30", "10-31T01:00", "10-31T01:30", "10-31T02:00", "10-31T02:30"]
        );
    }

    #[test]
    fn refuses_what_it_cannot_run() {
        for bad in [
            "", "* * * *", "* * * * * *", "60 * * * *", "* 24 * * *", "* * 0 * *", "* * * 13 *", "* * * * 8", "5-1 * * * *",
            "*/0 * * * *", "*/60 * * * *", "+5 * * * *", "a * * * *", "1,,2 * * * *", "- * * * *", "0 0 30 2 *", "0 0 31 4,6 *",
        ] {
            assert!(Schedule::parse(bad).is_err(), "{bad:?}");
        }
        assert!(Schedule::parse("61 * * * *").unwrap_err().contains("minute"));
        assert_eq!(Schedule::parse(" 0  8 * * *").unwrap().text(), "0 8 * * *");
    }
}
