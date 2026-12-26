//! Wall-clock and interval scheduling math in the Linux host's local timezone.
//!
//! Uses `libc::localtime_r` and `libc::mktime` directly (zero extra crate
//! dependencies) so schedules follow `/etc/localtime` and `TZ` including DST
//! transitions. Pure calendar math is decoupled via [`TimezoneOps`] for
//! deterministic unit testing.

use time::{Date, Duration, Month};

/// Supported cadence modes for `scheduled_tasks.schedule_mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleMode {
    Interval,
    Daily,
    Weekly,
    Biweekly,
}

impl ScheduleMode {
    /// Parse a persisted or wire schedule mode string.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "interval" => Some(Self::Interval),
            "daily" => Some(Self::Daily),
            "weekly" => Some(Self::Weekly),
            "biweekly" => Some(Self::Biweekly),
            _ => None,
        }
    }

    /// Canonical wire/DB string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Interval => "interval",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Biweekly => "biweekly",
        }
    }

    /// Whether this mode targets a local wall-clock time rather than a fixed interval.
    pub const fn is_wall_clock(self) -> bool {
        matches!(self, Self::Daily | Self::Weekly | Self::Biweekly)
    }
}

/// Schedule specification for computing the next run timestamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSchedule {
    pub enabled: bool,
    pub mode: ScheduleMode,
    pub interval_secs: i64,
    /// ISO-8601 day of week (`1` = Monday .. `7` = Sunday).
    pub day_of_week: u8,
    /// Local hour (`0..=23`).
    pub hour: u8,
    /// Local minute (`0..=59`).
    pub minute: u8,
    /// Local `YYYY-MM-DD` anchor date for biweekly 14-day parity.
    pub anchor_date: Option<String>,
}

/// Decomposed local wall-clock instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalWallClock {
    pub date: Date,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub utc_offset_secs: i64,
}

/// Abstraction over local timezone conversions for deterministic tests.
pub trait TimezoneOps {
    /// Convert a Unix timestamp (seconds) into a local wall-clock instant.
    fn unix_to_local(&self, unix_secs: i64) -> Option<LocalWallClock>;

    /// Convert a local wall-clock date and `HH:MM:SS` into a Unix timestamp (seconds).
    fn local_to_unix(&self, date: Date, hour: u8, minute: u8, second: u8) -> Option<i64>;
}

/// Production timezone adapter backed by Linux `localtime_r` / `mktime`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemLocalTz;

impl TimezoneOps for SystemLocalTz {
    fn unix_to_local(&self, unix_secs: i64) -> Option<LocalWallClock> {
        local_wall_clock(unix_secs)
    }

    fn local_to_unix(&self, date: Date, hour: u8, minute: u8, second: u8) -> Option<i64> {
        local_to_unix_secs(date, hour, minute, second)
    }
}

/// Convert a Unix timestamp (seconds) to local wall-clock components via `localtime_r`.
pub fn local_wall_clock(unix_secs: i64) -> Option<LocalWallClock> {
    let raw_time: libc::time_t = unix_secs;
    // SAFETY: `libc::tm` is a plain C struct of integers/pointers where all-zero
    // is a valid initial state before `localtime_r` populates every field.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: `raw_time` and `tm` are valid stack locals; `localtime_r` is thread-safe.
    let ptr = unsafe { libc::localtime_r(&raw_time, &mut tm) };
    if ptr.is_null() {
        return None;
    }
    let year = tm.tm_year.checked_add(1900)?;
    let month_num = u8::try_from(tm.tm_mon.checked_add(1)?).ok()?;
    let month = Month::try_from(month_num).ok()?;
    let day = u8::try_from(tm.tm_mday).ok()?;
    let date = Date::from_calendar_date(year, month, day).ok()?;
    let hour = u8::try_from(tm.tm_hour).ok()?;
    let minute = u8::try_from(tm.tm_min).ok()?;
    let second = u8::try_from(tm.tm_sec.min(59)).ok()?;
    Some(LocalWallClock {
        date,
        hour,
        minute,
        second,
        utc_offset_secs: tm.tm_gmtoff,
    })
}

/// Convert a local wall-clock date and time to a Unix timestamp (seconds) via `mktime`.
pub fn local_to_unix_secs(date: Date, hour: u8, minute: u8, second: u8) -> Option<i64> {
    // SAFETY: `libc::tm` is a plain C struct where all-zero is a valid initial state.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = date.year().checked_sub(1900)?;
    tm.tm_mon = i32::from(u8::from(date.month())).checked_sub(1)?;
    tm.tm_mday = i32::from(date.day());
    tm.tm_hour = i32::from(hour);
    tm.tm_min = i32::from(minute);
    tm.tm_sec = i32::from(second);
    // Let glibc determine whether DST is in effect for this wall-clock instant.
    tm.tm_isdst = -1;
    // SAFETY: `tm` is a valid initialized `libc::tm` on the stack.
    let secs = unsafe { libc::mktime(&mut tm) };
    if secs == -1 {
        return None;
    }
    Some(secs)
}

/// Format a `time::Date` as `YYYY-MM-DD`.
pub fn format_date(date: Date) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

/// Parse a `YYYY-MM-DD` string into a `time::Date`.
pub fn parse_date(raw: &str) -> Option<Date> {
    let mut parts = raw.trim().split('-');
    let year: i32 = parts.next()?.parse().ok()?;
    let month_num: u8 = parts.next()?.parse().ok()?;
    let day: u8 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let month = Month::try_from(month_num).ok()?;
    Date::from_calendar_date(year, month, day).ok()
}

/// Human-readable server local timezone label, e.g. `"America/Sao_Paulo (UTC-03:00)"`.
pub fn server_timezone_label(now_secs: i64) -> String {
    let offset_secs = local_wall_clock(now_secs)
        .map(|wc| wc.utc_offset_secs)
        .unwrap_or(0);
    let sign = if offset_secs >= 0 { '+' } else { '-' };
    let abs = offset_secs.unsigned_abs();
    let hours = abs / 3600;
    let mins = (abs % 3600) / 60;
    let offset_str = format!("UTC{sign}{hours:02}:{mins:02}");

    if let Some(name) = detect_iana_tz_name() {
        format!("{name} ({offset_str})")
    } else {
        offset_str
    }
}

fn detect_iana_tz_name() -> Option<String> {
    if let Ok(tz) = std::env::var("TZ") {
        let trimmed = tz.trim().trim_start_matches(':');
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    let target = std::fs::read_link("/etc/localtime").ok()?;
    let text = target.to_string_lossy();
    if let Some((_, zone)) = text.rsplit_once("zoneinfo/") {
        let cleaned = zone.trim_matches('/');
        if !cleaned.is_empty() {
            return Some(cleaned.to_owned());
        }
    }
    None
}

/// Compute the initial local anchor date for a `biweekly` schedule: the next
/// strictly future local occurrence matching `(day_of_week, hour, minute)`.
pub fn compute_anchor_date(
    now_secs: i64,
    day_of_week: u8,
    hour: u8,
    minute: u8,
    tz: &impl TimezoneOps,
) -> Option<Date> {
    let today = tz.unix_to_local(now_secs)?.date;
    for offset in 0..=7 {
        let candidate = today.checked_add(Duration::days(offset))?;
        if candidate.weekday().number_from_monday() != day_of_week {
            continue;
        }
        if let Some(ts) = tz.local_to_unix(candidate, hour, minute, 0)
            && ts > now_secs
        {
            return Some(candidate);
        }
    }
    None
}

/// Compute the next run timestamp (Unix milliseconds) strictly after `now_ms`.
/// Returns `None` when the task is disabled or cannot be scheduled.
pub fn next_run_ms(spec: &TaskSchedule, now_ms: i64, tz: &impl TimezoneOps) -> Option<i64> {
    if !spec.enabled {
        return None;
    }
    match spec.mode {
        ScheduleMode::Interval => {
            let secs = spec.interval_secs.max(1);
            Some(now_ms.saturating_add(secs.saturating_mul(1000)))
        }
        ScheduleMode::Daily => next_daily_ms(spec.hour, spec.minute, now_ms, tz),
        ScheduleMode::Weekly => {
            next_weekly_ms(spec.day_of_week, spec.hour, spec.minute, now_ms, tz)
        }
        ScheduleMode::Biweekly => next_biweekly_ms(
            spec.day_of_week,
            spec.hour,
            spec.minute,
            spec.anchor_date.as_deref(),
            now_ms,
            tz,
        ),
    }
}

fn next_daily_ms(hour: u8, minute: u8, now_ms: i64, tz: &impl TimezoneOps) -> Option<i64> {
    let now_secs = now_ms.div_euclid(1000);
    let today = tz.unix_to_local(now_secs)?.date;
    for offset in 0..=2 {
        let candidate = today.checked_add(Duration::days(offset))?;
        if let Some(ts) = tz.local_to_unix(candidate, hour, minute, 0)
            && ts > now_secs
        {
            return Some(ts.saturating_mul(1000));
        }
    }
    None
}

fn next_weekly_ms(
    day_of_week: u8,
    hour: u8,
    minute: u8,
    now_ms: i64,
    tz: &impl TimezoneOps,
) -> Option<i64> {
    let now_secs = now_ms.div_euclid(1000);
    let today = tz.unix_to_local(now_secs)?.date;
    for offset in 0..=8 {
        let candidate = today.checked_add(Duration::days(offset))?;
        if candidate.weekday().number_from_monday() != day_of_week {
            continue;
        }
        if let Some(ts) = tz.local_to_unix(candidate, hour, minute, 0)
            && ts > now_secs
        {
            return Some(ts.saturating_mul(1000));
        }
    }
    None
}

fn next_biweekly_ms(
    day_of_week: u8,
    hour: u8,
    minute: u8,
    anchor_raw: Option<&str>,
    now_ms: i64,
    tz: &impl TimezoneOps,
) -> Option<i64> {
    let now_secs = now_ms.div_euclid(1000);
    let today = tz.unix_to_local(now_secs)?.date;
    let anchor = anchor_raw
        .and_then(parse_date)
        .or_else(|| compute_anchor_date(now_secs, day_of_week, hour, minute, tz))?;
    for offset in 0..=15 {
        let candidate = today.checked_add(Duration::days(offset))?;
        if candidate.weekday().number_from_monday() != day_of_week {
            continue;
        }
        let delta_days = (candidate - anchor).whole_days();
        if delta_days.rem_euclid(14) != 0 {
            continue;
        }
        if let Some(ts) = tz.local_to_unix(candidate, hour, minute, 0)
            && ts > now_secs
        {
            return Some(ts.saturating_mul(1000));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::{OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};

    struct FixedOffsetTz(i32);

    impl TimezoneOps for FixedOffsetTz {
        fn unix_to_local(&self, unix_secs: i64) -> Option<LocalWallClock> {
            let offset = UtcOffset::from_whole_seconds(self.0).ok()?;
            let dt = OffsetDateTime::from_unix_timestamp(unix_secs)
                .ok()?
                .to_offset(offset);
            Some(LocalWallClock {
                date: dt.date(),
                hour: dt.hour(),
                minute: dt.minute(),
                second: dt.second(),
                utc_offset_secs: i64::from(self.0),
            })
        }

        fn local_to_unix(&self, date: Date, hour: u8, minute: u8, second: u8) -> Option<i64> {
            let offset = UtcOffset::from_whole_seconds(self.0).ok()?;
            let t = Time::from_hms(hour, minute, second).ok()?;
            Some(
                PrimitiveDateTime::new(date, t)
                    .assume_offset(offset)
                    .unix_timestamp(),
            )
        }
    }

    /// Simulates a timezone with a DST offset transition at `switch_unix_secs`.
    struct DstShiftTz {
        before_offset: i32,
        after_offset: i32,
        switch_unix_secs: i64,
    }

    impl TimezoneOps for DstShiftTz {
        fn unix_to_local(&self, unix_secs: i64) -> Option<LocalWallClock> {
            let off = if unix_secs < self.switch_unix_secs {
                self.before_offset
            } else {
                self.after_offset
            };
            FixedOffsetTz(off).unix_to_local(unix_secs)
        }

        fn local_to_unix(&self, date: Date, hour: u8, minute: u8, second: u8) -> Option<i64> {
            let before_ts =
                FixedOffsetTz(self.before_offset).local_to_unix(date, hour, minute, second)?;
            if before_ts < self.switch_unix_secs {
                return Some(before_ts);
            }
            FixedOffsetTz(self.after_offset).local_to_unix(date, hour, minute, second)
        }
    }

    fn ts_ms(tz: &impl TimezoneOps, y: i32, m: u8, d: u8, h: u8, min: u8, s: u8) -> i64 {
        let month = Month::try_from(m).expect("valid month");
        let date = Date::from_calendar_date(y, month, d).expect("valid date");
        tz.local_to_unix(date, h, min, s).expect("valid ts") * 1000
    }

    #[test]
    fn disabled_task_has_no_next_run() {
        let tz = FixedOffsetTz(0);
        let spec = TaskSchedule {
            enabled: false,
            mode: ScheduleMode::Daily,
            interval_secs: 3600,
            day_of_week: 7,
            hour: 3,
            minute: 0,
            anchor_date: None,
        };
        assert_eq!(
            next_run_ms(&spec, ts_ms(&tz, 2026, 6, 1, 1, 0, 0), &tz),
            None
        );
    }

    #[test]
    fn interval_mode_adds_interval() {
        let tz = FixedOffsetTz(0);
        let now = ts_ms(&tz, 2026, 6, 1, 12, 0, 0);
        let spec = TaskSchedule {
            enabled: true,
            mode: ScheduleMode::Interval,
            interval_secs: 900,
            day_of_week: 7,
            hour: 3,
            minute: 0,
            anchor_date: None,
        };
        assert_eq!(next_run_ms(&spec, now, &tz), Some(now + 900_000));
    }

    #[test]
    fn daily_before_at_and_after_target_plus_leap_year_and_year_end() {
        let tz = FixedOffsetTz(-3 * 3600);
        let spec = TaskSchedule {
            enabled: true,
            mode: ScheduleMode::Daily,
            interval_secs: 21600,
            day_of_week: 7,
            hour: 3,
            minute: 30,
            anchor_date: None,
        };
        // Before 03:30 -> same day 03:30.
        assert_eq!(
            next_run_ms(&spec, ts_ms(&tz, 2028, 2, 28, 3, 29, 59), &tz),
            Some(ts_ms(&tz, 2028, 2, 28, 3, 30, 0))
        );
        // At 03:30:00 -> next day (leap day 2028-02-29).
        assert_eq!(
            next_run_ms(&spec, ts_ms(&tz, 2028, 2, 28, 3, 30, 0), &tz),
            Some(ts_ms(&tz, 2028, 2, 29, 3, 30, 0))
        );
        // After 03:30 on leap day -> 2028-03-01.
        assert_eq!(
            next_run_ms(&spec, ts_ms(&tz, 2028, 2, 29, 10, 0, 0), &tz),
            Some(ts_ms(&tz, 2028, 3, 1, 3, 30, 0))
        );
        // Year rollover: 2026-12-31 23:00 -> 2027-01-01 03:30.
        assert_eq!(
            next_run_ms(&spec, ts_ms(&tz, 2026, 12, 31, 23, 0, 0), &tz),
            Some(ts_ms(&tz, 2027, 1, 1, 3, 30, 0))
        );
    }

    #[test]
    fn weekly_same_day_and_wraparound() {
        let tz = FixedOffsetTz(0);
        // 2026-06-07 is Sunday (ISO 7); 2026-06-08 is Monday (ISO 1).
        let spec_sun = TaskSchedule {
            enabled: true,
            mode: ScheduleMode::Weekly,
            interval_secs: 21600,
            day_of_week: 7,
            hour: 4,
            minute: 0,
            anchor_date: None,
        };
        // Sunday 03:00 -> same Sunday 04:00.
        assert_eq!(
            next_run_ms(&spec_sun, ts_ms(&tz, 2026, 6, 7, 3, 0, 0), &tz),
            Some(ts_ms(&tz, 2026, 6, 7, 4, 0, 0))
        );
        // Sunday 04:00 -> next Sunday 2026-06-14 04:00.
        assert_eq!(
            next_run_ms(&spec_sun, ts_ms(&tz, 2026, 6, 7, 4, 0, 0), &tz),
            Some(ts_ms(&tz, 2026, 6, 14, 4, 0, 0))
        );
        // Wrap Sunday -> Monday.
        let spec_mon = TaskSchedule {
            day_of_week: 1,
            ..spec_sun
        };
        assert_eq!(
            next_run_ms(&spec_mon, ts_ms(&tz, 2026, 6, 7, 22, 0, 0), &tz),
            Some(ts_ms(&tz, 2026, 6, 8, 4, 0, 0))
        );
    }

    #[test]
    fn biweekly_respects_14_day_anchor_parity() {
        let tz = FixedOffsetTz(0);
        // Anchor on Sunday 2026-06-07. On-weeks: Jun 7, Jun 21, Jul 5.
        let spec = TaskSchedule {
            enabled: true,
            mode: ScheduleMode::Biweekly,
            interval_secs: 21600,
            day_of_week: 7,
            hour: 3,
            minute: 0,
            anchor_date: Some("2026-06-07".to_owned()),
        };
        // Just after Jun 7 03:00 -> skips Jun 14 (off-week), lands on Jun 21 03:00.
        assert_eq!(
            next_run_ms(&spec, ts_ms(&tz, 2026, 6, 7, 3, 0, 1), &tz),
            Some(ts_ms(&tz, 2026, 6, 21, 3, 0, 0))
        );
        // On off-week Sunday Jun 14 01:00 -> still lands on Jun 21 03:00.
        assert_eq!(
            next_run_ms(&spec, ts_ms(&tz, 2026, 6, 14, 1, 0, 0), &tz),
            Some(ts_ms(&tz, 2026, 6, 21, 3, 0, 0))
        );
        // On on-week Sunday Jun 21 02:59 -> lands on Jun 21 03:00.
        assert_eq!(
            next_run_ms(&spec, ts_ms(&tz, 2026, 6, 21, 2, 59, 0), &tz),
            Some(ts_ms(&tz, 2026, 6, 21, 3, 0, 0))
        );
    }

    #[test]
    fn dst_fall_back_does_not_double_fire() {
        // Fall-back: UTC-04 -> UTC-05 at 2026-11-01 06:00 UTC (02:00 EDT -> 01:00 EST).
        let switch = FixedOffsetTz(0)
            .local_to_unix(
                Date::from_calendar_date(2026, Month::November, 1).expect("date"),
                6,
                0,
                0,
            )
            .expect("switch");
        let tz = DstShiftTz {
            before_offset: -4 * 3600,
            after_offset: -5 * 3600,
            switch_unix_secs: switch,
        };
        let spec = TaskSchedule {
            enabled: true,
            mode: ScheduleMode::Daily,
            interval_secs: 21600,
            day_of_week: 7,
            hour: 1,
            minute: 30,
            anchor_date: None,
        };
        // First 01:30 EDT = 05:30 UTC.
        let first_fire = next_run_ms(&spec, (switch - 3600) * 1000, &tz).expect("first fire");
        assert_eq!(first_fire, (switch - 1800) * 1000);
        // Immediately after first fire (05:30:01 UTC), next run must be Nov 2 01:30 EST, not Nov 1 again.
        let second_fire = next_run_ms(&spec, first_fire + 1000, &tz).expect("second fire");
        let expected_nov2 = FixedOffsetTz(-5 * 3600)
            .local_to_unix(
                Date::from_calendar_date(2026, Month::November, 2).expect("date"),
                1,
                30,
                0,
            )
            .expect("nov2")
            * 1000;
        assert_eq!(second_fire, expected_nov2);
    }
}
