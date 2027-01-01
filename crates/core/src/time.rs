//! Times are milliseconds since 1970 (UTC), which keeps usage records small and comparisons cheap.
//! 0 means "unknown". They become local time only when shown or written to a file.

use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Timelike, Utc};

pub type Ms = i64;
pub const SEC: Ms = 1000;
pub const MIN: Ms = 60 * SEC;
pub const HOUR: Ms = 60 * MIN;
pub const DAY: Ms = 24 * HOUR;

pub fn now() -> Ms {
    Utc::now().timestamp_millis()
}

pub fn local(t: Ms) -> DateTime<Local> {
    Local.timestamp_millis_opt(t).single().unwrap_or_else(|| DateTime::<Utc>::UNIX_EPOCH.with_timezone(&Local))
}

/// Reads an ISO 8601 time. Times without an offset are taken as UTC. Returns 0 when it isn't a time.
pub fn parse(s: &str) -> Ms {
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return clamp(d.timestamp_millis());
    }
    match s.parse::<NaiveDateTime>() {
        Ok(d) => clamp(d.and_utc().timestamp_millis()),
        Err(_) => 0,
    }
}

fn clamp(t: Ms) -> Ms {
    t.max(0) // .NET's empty date is the year 1
}

pub fn to_iso_local(t: Ms) -> String {
    if t == 0 {
        return "0001-01-01T00:00:00".into();
    }
    local(t).to_rfc3339_opts(SecondsFormat::Millis, false)
}

pub fn to_iso_utc(t: Ms) -> String {
    Utc.timestamp_millis_opt(t).single().unwrap_or_default().to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn format(t: Ms, f: &str) -> String {
    local(t).format(f).to_string()
}

pub fn same_day(a: Ms, b: Ms) -> bool {
    local(a).date_naive() == local(b).date_naive()
}

pub fn date_start(d: NaiveDate) -> Ms {
    let midnight = d.and_hms_opt(0, 0, 0).unwrap_or_default();
    // on a day whose midnight is skipped by daylight saving, the day starts an hour later
    Local
        .from_local_datetime(&midnight)
        .earliest()
        .or_else(|| Local.from_local_datetime(&(midnight + chrono::Duration::hours(1))).earliest())
        .map_or(0, |d| d.timestamp_millis())
}

pub fn day_start(t: Ms) -> Ms {
    date_start(local(t).date_naive())
}

/// Midnight `days` days before the day of `t`.
pub fn days_before(t: Ms, days: i64) -> Ms {
    date_start(local(t).date_naive() - chrono::Duration::days(days))
}

pub fn hour_start(t: Ms) -> Ms {
    let d = local(t);
    t - (d.minute() as Ms * MIN + d.second() as Ms * SEC + t.rem_euclid(SEC))
}

/// yyyymmdd as a number: a cheap key for grouping by day.
pub fn day_key(t: Ms) -> i32 {
    let d = local(t);
    d.year() * 10_000 + d.month() as i32 * 100 + d.day() as i32
}

/// Milliseconds since 1970 of a file's last change (0 when unknown).
pub fn modified(path: &std::path::Path) -> Ms {
    std::fs::metadata(path).and_then(|m| m.modified()).map_or(0, from_system)
}

pub fn from_system(t: std::time::SystemTime) -> Ms {
    t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as Ms)
}

/// serde for history files: the same local ISO times Overseer 0.3 wrote, so both can read them.
pub mod iso {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(t: &super::Ms, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::to_iso_local(*t))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<super::Ms, D::Error> {
        Ok(super::parse(&String::deserialize(d)?))
    }
}

/// [`day_start`], remembering the last day asked for: records come mostly in order, and time zones are slow to look up.
pub fn day_start_cached(t: Ms) -> Ms {
    use std::cell::Cell;
    thread_local!(static DAY_SPAN: Cell<(Ms, Ms)> = const { Cell::new((0, 0)) });
    let (start, end) = DAY_SPAN.get();
    if t >= start && t < end {
        return start;
    }
    let start = day_start(t);
    let end = days_before(t, -1);
    DAY_SPAN.set((start, end));
    start
}
