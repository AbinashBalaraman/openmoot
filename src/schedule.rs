// Pure schedule helpers: check-in timetables, meeting windows, timezone math.
use chrono::{DateTime, Datelike, Duration, NaiveDate, Offset, TimeZone, Utc};
use chrono_tz::Tz;
use serde_json::{json, Value};
use std::str::FromStr;

pub const DAY_NAMES: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
pub const CHECKIN_MIN_EVERY_MINUTES: i64 = 5;
pub const CHECKIN_MAX_EVERY_MINUTES: i64 = 12 * 60;
pub const CHECKIN_MIN_LENGTH: i64 = 2;
pub const CHECKIN_MAX_LENGTH: i64 = 60;
pub const MEETING_MAX: usize = 12;

pub fn default_checkins() -> Value {
    json!({"v":2,"on":true,"first":"09:00","every":1,"last":"17:00","days":[0,1,2,3,4,5,6],"minutes":10,"by":null})
}

pub fn default_meetings() -> Vec<Value> {
    vec![
        json!({"id":"morning","name":"Morning meeting","opens":"09:00","closes":"09:30","days":[0,1,2,3,4,5,6]}),
        json!({"id":"evening","name":"Evening meeting","opens":"17:00","closes":"17:30","days":[0,1,2,3,4,5,6]}),
    ]
}

pub fn parse_time(v: &Value) -> Option<i64> {
    let s = v.as_str()?;
    let b = s.as_bytes();
    if b.len() != 5 || b[2] != b':' {
        return None;
    }
    if !b[0].is_ascii_digit()
        || !b[1].is_ascii_digit()
        || !b[3].is_ascii_digit()
        || !b[4].is_ascii_digit()
    {
        return None;
    }
    let h: i64 = s[0..2].parse().ok()?;
    let m: i64 = s[3..5].parse().ok()?;
    if !(0..24).contains(&h) || !(0..60).contains(&m) {
        return None;
    }
    Some(h * 60 + m)
}

pub fn fmt_hhmm(minutes: i64) -> String {
    let total = ((minutes.rem_euclid(1440)) + 1440) % 1440;
    format!("{:02}:{:02}", total / 60, total % 60)
}

pub fn time_label(minutes: i64) -> String {
    let total = ((minutes.rem_euclid(1440)) + 1440) % 1440;
    let h24 = total / 60;
    let m = total % 60;
    let h = if h24 % 12 == 0 { 12 } else { h24 % 12 };
    format!("{}:{:02} {}", h, m, if h24 < 12 { "AM" } else { "PM" })
}

pub fn zone_name(tz: &str) -> String {
    match tz {
        "Asia/Kolkata" | "Asia/Calcutta" => "India time".into(),
        "UTC" | "Etc/UTC" => "UTC".into(),
        other => format!(
            "{} time",
            other.rsplit('/').next().unwrap_or(other).replace('_', " ")
        ),
    }
}

pub fn parse_tz(tz: &str) -> Result<Tz, ()> {
    Tz::from_str(tz).map_err(|_| ())
}

pub fn format_zoned_time(dt: DateTime<Utc>, tz: &str) -> String {
    match parse_tz(tz) {
        Ok(z) => dt.with_timezone(&z).format("%-I:%M %p").to_string(),
        Err(_) => dt.format("%H:%M").to_string(),
    }
}

pub fn local_parts(dt: DateTime<Utc>, tz: &str) -> (String, u32, i64) {
    let z = parse_tz(tz).unwrap_or(chrono_tz::UTC);
    let l = dt.with_timezone(&z);
    (
        l.format("%Y-%m-%d").to_string(),
        l.weekday().num_days_from_sunday(),
        l.offset().fix().local_minus_utc() as i64,
    )
}

pub fn zoned_to_utc(day: &str, minutes: i64, tz: &str) -> DateTime<Utc> {
    let z = parse_tz(tz).unwrap_or(chrono_tz::UTC);
    let date =
        NaiveDate::parse_from_str(day, "%Y-%m-%d").unwrap_or_else(|_| Utc::now().date_naive());
    let total = minutes.rem_euclid(1440);
    let naive = date
        .and_hms_opt((total / 60) as u32, (total % 60) as u32, 0)
        .unwrap();
    z.from_local_datetime(&naive)
        .earliest()
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or_else(|| Utc.from_utc_datetime(&naive))
}

pub fn add_days(day: &str, delta: i64) -> String {
    let d = NaiveDate::parse_from_str(day, "%Y-%m-%d").unwrap_or_else(|_| Utc::now().date_naive());
    (d + Duration::days(delta)).format("%Y-%m-%d").to_string()
}

pub fn format_day_long(day: &str) -> String {
    let d = NaiveDate::parse_from_str(day, "%Y-%m-%d").unwrap_or_else(|_| Utc::now().date_naive());
    format!(
        "{}, {} {}, {}",
        DAY_NAMES[d.weekday().num_days_from_sunday() as usize],
        MONTHS[(d.month() - 1) as usize],
        d.day(),
        d.year()
    )
}

pub fn clean_days(v: &Value) -> Vec<i64> {
    let mut out: Vec<i64> = Vec::new();
    if let Some(arr) = v.as_array() {
        for x in arr {
            let n = x
                .as_i64()
                .or_else(|| x.as_f64().map(|f| f as i64))
                .or_else(|| x.as_str().and_then(|s| s.parse().ok()));
            if let Some(n) = n {
                if (0..=6).contains(&n) && !out.contains(&n) {
                    out.push(n);
                }
            }
        }
    }
    out.sort_unstable();
    out
}

pub fn describe_days(days: &[i64]) -> String {
    let mut list: Vec<i64> = days.to_vec();
    list.sort_unstable();
    list.dedup();
    if list.len() == 7 {
        return "every day".into();
    }
    if list.is_empty() {
        return "no days".into();
    }
    let mut runs: Vec<Vec<i64>> = Vec::new();
    for d in list {
        match runs.last_mut() {
            Some(last) if d == *last.last().unwrap() + 1 => last.push(d),
            _ => runs.push(vec![d]),
        }
    }
    runs.iter()
        .map(|run| {
            if run.len() >= 3 {
                format!(
                    "{} to {}",
                    DAY_NAMES[run[0] as usize],
                    DAY_NAMES[*run.last().unwrap() as usize]
                )
            } else {
                run.iter()
                    .map(|d| DAY_NAMES[*d as usize])
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn describe_frequency(every: f64) -> String {
    if (every - 1.0).abs() < 1e-9 {
        return "every hour".into();
    }
    let minutes = (every * 60.0).round() as i64;
    if minutes < 60 {
        return format!("every {} minutes", minutes);
    }
    if (every.fract()).abs() < 1e-9 {
        return format!("every {} hours", every as i64);
    }
    let whole = every.floor() as i64;
    let rest = ((every - whole as f64) * 60.0).round() as i64;
    format!("every {} hours and {} minutes", whole, rest)
}

fn slots_between(start: i64, every_minutes: i64, end: i64) -> Vec<i64> {
    let step = every_minutes.max(CHECKIN_MIN_EVERY_MINUTES);
    let mut out = Vec::new();
    let mut m = start;
    while m <= end {
        out.push(m);
        m += step;
    }
    out
}

pub fn validate_checkins(input: &Value, previous: &Value) -> Result<Value, String> {
    let on = input
        .get("on")
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| previous.get("on").and_then(|v| v.as_bool()).unwrap_or(true));
    let first = input
        .get("first")
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or_else(|| previous.get("first").cloned().unwrap_or(json!("09:00")));
    let last = input
        .get("last")
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or_else(|| previous.get("last").cloned().unwrap_or(json!("17:00")));
    let every_v = input
        .get("every")
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or_else(|| previous.get("every").cloned().unwrap_or(json!(1)));
    let minutes_v = input
        .get("minutes")
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or_else(|| previous.get("minutes").cloned().unwrap_or(json!(10)));
    let days = if input.get("days").map(|v| !v.is_null()).unwrap_or(false) {
        if !input.get("days").unwrap().is_array() {
            return Err("Pick the days.".into());
        }
        clean_days(input.get("days").unwrap())
    } else {
        previous
            .get("days")
            .map(clean_days)
            .unwrap_or_else(|| vec![0, 1, 2, 3, 4, 5, 6])
    };
    let start = parse_time(&first)
        .ok_or("Pick the time of the first and the last check-in, like 09:00 and 17:00.")?;
    let end = parse_time(&last)
        .ok_or("Pick the time of the first and the last check-in, like 09:00 and 17:00.")?;
    let every = every_v
        .as_f64()
        .filter(|f| f.is_finite())
        .ok_or("Pick how often bots check in, from every 5 minutes to every 12 hours.")?;
    let every_minutes = (every * 60.0).round() as i64;
    if ((every * 60.0) - every_minutes as f64).abs() > 1e-6
        || every_minutes < CHECKIN_MIN_EVERY_MINUTES
        || every_minutes > CHECKIN_MAX_EVERY_MINUTES
        || every_minutes % 5 != 0
    {
        return Err("Pick how often bots check in: from every 5 minutes to every 12 hours, in steps of 5 minutes.".into());
    }
    let minutes = minutes_v.as_i64().or_else(|| {
        minutes_v
            .as_f64()
            .filter(|f| f.fract() == 0.0)
            .map(|f| f as i64)
    });
    let minutes = match minutes {
        Some(m) if m >= CHECKIN_MIN_LENGTH && m <= CHECKIN_MAX_LENGTH => m,
        _ => {
            return Err(format!(
                "Pick how long each check-in lasts: from {} to {} minutes.",
                CHECKIN_MIN_LENGTH, CHECKIN_MAX_LENGTH
            ))
        }
    };
    if start >= end {
        return Err("The last check-in has to come after the first.".into());
    }
    let slots = slots_between(start, every_minutes, end);
    if slots.len() > 1 && minutes >= every_minutes {
        return Err("Each check-in has to be shorter than the time between two check-ins. Pick a shorter check-in, or check in less often.".into());
    }
    if *slots.last().unwrap() + minutes > 1440 {
        return Err("The last check-in has to be over by midnight. Pick an earlier time for the last check-in, or a shorter check-in.".into());
    }
    Ok(
        json!({"v":2,"on":on,"first":first,"every":every,"last":last,"days":days,"minutes":minutes,"by":input.get("by").cloned().unwrap_or(Value::Null)}),
    )
}

pub fn checkin_slots(cfg: &Value) -> Vec<i64> {
    if !cfg.get("on").and_then(|v| v.as_bool()).unwrap_or(true) {
        return vec![];
    }
    let start = match parse_time(cfg.get("first").unwrap_or(&Value::Null)) {
        Some(v) => v,
        None => return vec![],
    };
    let end = match parse_time(cfg.get("last").unwrap_or(&Value::Null)) {
        Some(v) => v,
        None => return vec![],
    };
    if start > end {
        return vec![];
    }
    let every = cfg.get("every").and_then(|v| v.as_f64()).unwrap_or(1.0);
    slots_between(start, (every * 60.0).round() as i64, end)
}

fn compress_numbers(values: &[i64]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut start: Option<i64> = None;
    let mut prev = 0i64;
    for &n in values {
        if start.is_none() {
            start = Some(n);
            prev = n;
            continue;
        }
        if n == prev + 1 {
            prev = n;
            continue;
        }
        let s = start.unwrap();
        out.push(if s == prev {
            s.to_string()
        } else {
            format!("{}-{}", s, prev)
        });
        start = Some(n);
        prev = n;
    }
    if let Some(s) = start {
        out.push(if s == prev {
            s.to_string()
        } else {
            format!("{}-{}", s, prev)
        });
    }
    out.join(",")
}

pub fn build_cron(cfg: &Value) -> String {
    if !cfg.get("on").and_then(|v| v.as_bool()).unwrap_or(true) {
        return String::new();
    }
    let first = match parse_time(cfg.get("first").unwrap_or(&Value::Null)) {
        Some(v) => v,
        None => return String::new(),
    };
    let last = match parse_time(cfg.get("last").unwrap_or(&Value::Null)) {
        Some(v) => v,
        None => return String::new(),
    };
    let every_minutes =
        (cfg.get("every").and_then(|v| v.as_f64()).unwrap_or(1.0) * 60.0).round() as i64;
    if every_minutes < 1 {
        return String::new();
    }
    let days = clean_days(cfg.get("days").unwrap_or(&json!([0, 1, 2, 3, 4, 5, 6])));
    let dow = if days.len() == 7 || days.is_empty() {
        "*".to_string()
    } else {
        compress_numbers(&days)
    };
    if every_minutes < 60 {
        let mut hours: Vec<i64> = Vec::new();
        let mut minutes: Vec<i64> = Vec::new();
        let mut m = first;
        while m <= last {
            if !hours.contains(&(m / 60)) {
                hours.push(m / 60);
            }
            if !minutes.contains(&(m % 60)) {
                minutes.push(m % 60);
            }
            m += every_minutes;
        }
        hours.sort_unstable();
        minutes.sort_unstable();
        let mins = minutes
            .iter()
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join(",");
        return format!("{} {} * * {}", mins, compress_numbers(&hours), dow);
    }
    let step_hours = every_minutes / 60;
    if every_minutes % 60 == 0 && first % 60 == last % 60 {
        let start_hour = first / 60;
        let end_hour = last / 60;
        let range = if step_hours == 1 {
            format!("{}-{}", start_hour, end_hour)
        } else {
            format!("{}-{}/{}", start_hour, end_hour, step_hours)
        };
        return format!("{} {} * * {}", first % 60, range, dow);
    }
    let mut pairs: Vec<(i64, Vec<i64>)> = Vec::new();
    let mut m = first;
    while m <= last {
        let mm = m % 60;
        let h = m / 60;
        match pairs.iter_mut().find(|p| p.0 == mm) {
            Some(p) => p.1.push(h),
            None => pairs.push((mm, vec![h])),
        }
        m += every_minutes;
    }
    pairs
        .iter()
        .map(|(mm, hs)| format!("{} {} * * {}", mm, compress_numbers(hs), dow))
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn describe_checkins(cfg: &Value, tz: &str) -> Value {
    let on = cfg.get("on").and_then(|v| v.as_bool()).unwrap_or(true);
    let first = cfg.get("first").and_then(|v| v.as_str()).unwrap_or("09:00");
    let last = cfg.get("last").and_then(|v| v.as_str()).unwrap_or("17:00");
    let every = cfg.get("every").and_then(|v| v.as_f64()).unwrap_or(1.0);
    let days = clean_days(cfg.get("days").unwrap_or(&json!([0, 1, 2, 3, 4, 5, 6])));
    let slots = checkin_slots(cfg);
    let zone = zone_name(tz);
    let freq = describe_frequency(every);
    let every_minutes = (every * 60.0).round() as i64;
    let minute = parse_time(&json!(first)).unwrap_or(0) % 60;
    let at = if every_minutes >= 60 && every_minutes % 60 == 0 {
        format!("at :{:02}", minute)
    } else {
        String::new()
    };
    let mut freq_words = freq.clone();
    if (every - 1.0).abs() < 1e-9 && minute == 0 {
        freq_words = "every hour on the hour".into();
    } else if every_minutes >= 60 && every_minutes % 60 == 0 && minute == 0 {
        freq_words = format!("{} on the hour", freq);
    } else if !at.is_empty() && (every - 1.0).abs() < 1e-9 {
        freq_words = format!("every hour {}", at);
    } else if !at.is_empty() && every_minutes >= 60 {
        freq_words = format!("{} {}", freq, at);
    }
    let range = format!(
        "{} to {}",
        time_label(parse_time(&json!(first)).unwrap_or(540)),
        time_label(parse_time(&json!(last)).unwrap_or(1020))
    );
    let words = if on {
        format!(
            "{}, {} {}, {}",
            freq_words,
            range,
            zone,
            describe_days(&days)
        )
    } else {
        "off".into()
    };
    let short = if on {
        format!("{}, {}", freq, range)
    } else {
        "off".into()
    };
    json!({
        "on": on, "words": words, "short": short, "at": at,
        "cron": if on { build_cron(cfg) } else { String::new() },
        "times": slots.iter().map(|m| fmt_hhmm(*m)).collect::<Vec<_>>(),
        "minutes": cfg.get("minutes").and_then(|v| v.as_i64()).unwrap_or(10),
    })
}

pub fn validate_meetings(input: &Value) -> Result<Vec<Value>, String> {
    let arr = input.as_array().ok_or("Meetings must be a list.")?;
    if arr.len() > MEETING_MAX {
        return Err(format!("A room can have up to {} meetings.", MEETING_MAX));
    }
    let mut out: Vec<Value> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (i, raw) in arr.iter().enumerate() {
        let name = raw
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if name.is_empty() {
            return Err(format!("Meeting {}: give each meeting a name.", i + 1));
        }
        if name.chars().count() > 40 {
            return Err(format!(
                "Meeting {}: keep the name to 40 characters or fewer.",
                i + 1
            ));
        }
        let opens = raw.get("opens").cloned().unwrap_or(Value::Null);
        let closes = raw.get("closes").cloned().unwrap_or(Value::Null);
        if parse_time(&opens).is_none() || parse_time(&closes).is_none() {
            return Err(format!(
                "{}: pick when the meeting opens and when it closes.",
                name
            ));
        }
        if opens == closes {
            return Err(format!(
                "{}: the meeting can't open and close at the same time.",
                name
            ));
        }
        let days = clean_days(raw.get("days").unwrap_or(&json!([])));
        let mut id = match raw.get("id").and_then(|v| v.as_str()) {
            Some(s)
                if !s.is_empty()
                    && s.len() <= 40
                    && s.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                    && !seen.contains(&s.to_string()) =>
            {
                s.to_string()
            }
            _ => String::new(),
        };
        if id.is_empty() {
            let mut base: String = name
                .to_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect::<String>()
                .trim_matches('-')
                .chars()
                .take(24)
                .collect();
            if base.is_empty() {
                base = format!("meeting-{}", i + 1);
            }
            id = base.clone();
            let mut n = 2;
            while seen.contains(&id) {
                id = format!("{}-{}", base, n);
                n += 1;
            }
        }
        seen.push(id.clone());
        out.push(json!({"id": id, "name": name, "opens": opens, "closes": closes, "days": days}));
    }
    Ok(out)
}

pub fn meeting_opens_at(day: &str, meeting: &Value, tz: &str) -> (DateTime<Utc>, DateTime<Utc>) {
    let opens = parse_time(meeting.get("opens").unwrap_or(&Value::Null)).unwrap_or(540);
    let closes = parse_time(meeting.get("closes").unwrap_or(&Value::Null)).unwrap_or(600);
    let opens_at = zoned_to_utc(day, opens, tz);
    let closes_at = if closes < opens {
        zoned_to_utc(&add_days(day, 1), closes, tz)
    } else {
        zoned_to_utc(day, closes, tz)
    };
    (opens_at, closes_at)
}
