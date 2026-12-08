//! Times as the service sends them (ISO 8601) and as the UI shows them, without a
//! date library.

use std::time::{SystemTime, UNIX_EPOCH};

/// Now, in Unix milliseconds.
pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Civil {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
}

/// Unix seconds as calendar fields (UTC, or local after adding the offset).
pub fn civil(t: i64) -> Civil {
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    Civil { year, month, day, hour: (secs / 3600) as u32, minute: (secs % 3600 / 60) as u32 }
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// `2026-10-30T08:14:05.123Z` (or with an offset) as Unix milliseconds.
pub fn parse_iso(s: &str) -> Option<i64> {
    let s = s.trim();
    let num = |r: std::ops::Range<usize>| s.get(r).and_then(|d| d.parse::<i64>().ok());
    let (year, month, day) = (num(0..4)?, num(5..7)? as u32, num(8..10)? as u32);
    let (hour, minute, second) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let rest = s.get(19..).unwrap_or("");
    let (fraction, zone) = match rest.strip_prefix('.') {
        Some(r) => r.split_at(r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len())),
        None => ("", rest),
    };
    let millis = format!("{fraction:0<3}").get(0..3).and_then(|m| m.parse::<i64>().ok()).unwrap_or(0);
    let offset = match zone.as_bytes().first() {
        Some(b'+' | b'-') => {
            let sign = if zone.starts_with('-') { -1 } else { 1 };
            let digits = zone[1..].replace(':', "");
            sign * (digits.get(0..2)?.parse::<i64>().ok()? * 3600 + digits.get(2..4).and_then(|m| m.parse::<i64>().ok()).unwrap_or(0) * 60)
        }
        _ => 0,
    };
    let secs = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second - offset;
    Some(secs * 1000 + millis)
}

/// The computer's time zone at `t` (Unix seconds), in seconds east of UTC.
pub fn local_offset(t: i64) -> i64 {
    #[cfg(unix)]
    {
        // SAFETY: localtime_r only writes into the tm we pass.
        unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&(t as libc::time_t), &mut tm).is_null() {
                return 0;
            }
            tm.tm_gmtoff as i64
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
        use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime};
        // FILETIME counts 100 ns from 1601; the zone's rules for that date (summer time too).
        let Ok(ticks) = u64::try_from(t + 11_644_473_600).map(|s| s * 10_000_000) else { return 0 };
        let utc_file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
        // SAFETY: the calls only write into the structs passed; a null zone means the computer's.
        unsafe {
            let mut utc: SYSTEMTIME = std::mem::zeroed();
            let mut local: SYSTEMTIME = std::mem::zeroed();
            let mut local_file: FILETIME = std::mem::zeroed();
            if FileTimeToSystemTime(&utc_file, &mut utc) == 0
                || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
                || SystemTimeToFileTime(&local, &mut local_file) == 0
            {
                return 0;
            }
            let local_ticks = (u64::from(local_file.dwHighDateTime) << 32) | u64::from(local_file.dwLowDateTime);
            (local_ticks as i64 - ticks as i64) / 10_000_000
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = t;
        0
    }
}

fn local(ms: i64) -> Civil {
    let t = ms.div_euclid(1000);
    civil(t + local_offset(t))
}

/// Local time to the minute, using the system clock preference.
#[cfg(not(target_os = "macos"))]
pub fn clock(ms: i64) -> String {
    let c = local(ms);
    #[cfg(windows)]
    if let Some(formatted) = windows_clock(c) {
        return formatted;
    }
    #[cfg(target_os = "linux")]
    if uses_12_hour_clock() {
        return format!("{}:{:02} {}", (c.hour + 11) % 12 + 1, c.minute, if c.hour < 12 { "AM" } else { "PM" });
    }
    format!("{:02}:{:02}", c.hour, c.minute)
}

#[cfg(windows)]
fn windows_clock(c: Civil) -> Option<String> {
    use windows_sys::Win32::{
        Foundation::SYSTEMTIME,
        Globalization::{GetTimeFormatEx, TIME_NOSECONDS},
    };
    let time = SYSTEMTIME {
        wYear: c.year as u16,
        wMonth: c.month as u16,
        wDay: c.day as u16,
        wHour: c.hour as u16,
        wMinute: c.minute as u16,
        wSecond: 0,
        wMilliseconds: 0,
        wDayOfWeek: 0,
    };
    let mut buffer = [0u16; 128];
    // SAFETY: `time` is initialized and `buffer` is writable for its stated length.
    let len =
        unsafe { GetTimeFormatEx(std::ptr::null(), TIME_NOSECONDS, &time, std::ptr::null(), buffer.as_mut_ptr(), buffer.len() as i32) };
    (len > 1).then(|| String::from_utf16_lossy(&buffer[..len as usize - 1]))
}

/// Local time to the minute, using the system clock preference.
#[cfg(target_os = "macos")]
pub fn clock(ms: i64) -> String {
    use objc2::rc::Retained;
    use objc2_foundation::{NSDate, NSDateFormatter, NSDateFormatterStyle};
    thread_local! {
        static FORMATTER: Retained<NSDateFormatter> = {
            let formatter = NSDateFormatter::new();
            formatter.setTimeStyle(NSDateFormatterStyle::ShortStyle);
            formatter
        };
    }
    let date = NSDate::dateWithTimeIntervalSince1970(ms as f64 / 1000.0);
    FORMATTER.with(|formatter| formatter.stringFromDate(&date).to_string())
}

#[cfg(target_os = "linux")]
fn uses_12_hour_clock() -> bool {
    use std::sync::OnceLock;
    static TWELVE_HOUR: OnceLock<bool> = OnceLock::new();
    *TWELVE_HOUR.get_or_init(|| {
        // GNOME's clock preference takes precedence over LC_TIME. Read it once;
        // clock() is used on every rendered message.
        let gnome = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| desktop.split(':').any(|name| name == "GNOME"));
        if gnome
            && let Ok(output) =
                std::process::Command::new("gsettings").args(["get", "org.gnome.desktop.interface", "clock-format"]).output()
            && output.status.success()
        {
            match output.stdout.trim_ascii() {
                b"'12h'" => return true,
                b"'24h'" => return false,
                _ => {}
            }
        }
        // SAFETY: newlocale reads LC_TIME from the environment. T_FMT belongs
        // to the resulting locale and is read only before we free that locale.
        unsafe {
            let locale = libc::newlocale(libc::LC_TIME_MASK, c"".as_ptr(), std::ptr::null_mut());
            if locale.is_null() {
                return false;
            }
            let format = std::ffi::CStr::from_ptr(libc::nl_langinfo_l(libc::T_FMT, locale)).to_string_lossy();
            let twelve_hour = ["%I", "%OI", "%l", "%r"].into_iter().any(|field| format.contains(field));
            libc::freelocale(locale);
            twelve_hour
        }
    })
}

/// For the day dividers in a conversation: `Today`, `Yesterday`, `Monday 27 October`.
pub fn day(ms: i64, now: i64) -> String {
    let (c, today) = (local(ms), local(now));
    let d = days_from_civil(c.year, c.month, c.day);
    match days_from_civil(today.year, today.month, today.day) - d {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ if c.year == today.year => format!("{} {} {}", weekday(d), c.day, month_name(c.month)),
        _ => format!("{} {} {} {}", weekday(d), c.day, month_name(c.month), c.year),
    }
}

/// `hour`:00 local time on the day after `now` (Unix ms).
pub fn tomorrow_at(now: i64, hour: i64) -> i64 {
    days_ahead_at(now, 1, hour)
}

/// `hour`:00 local time `days` days after `now`'s (Unix ms).
pub fn days_ahead_at(now: i64, days: i64, hour: i64) -> i64 {
    local_at(now, days, hour * 60)
}

/// `minutes` past midnight, local time, `days` days after `now`'s (Unix ms).
pub fn local_at(now: i64, days: i64, minutes: i64) -> i64 {
    let local = (day_number(now) + days) * 86_400 + minutes * 60;
    // The zone's offset then (summer time may begin or end overnight).
    (local - local_offset(local - local_offset(local))) * 1000
}

/// Minutes past local midnight at `ms`.
pub fn minutes_of_day(ms: i64) -> i64 {
    let c = local(ms);
    i64::from(c.hour) * 60 + i64::from(c.minute)
}

/// A time of day as typed (`9`, `09:30`, `9.30`, `930`, `1745`, `2:30 PM`) in minutes past
/// midnight; None for anything else.
pub fn parse_clock(s: &str) -> Option<i64> {
    let s = s.trim();
    let suffix_at = s.len().saturating_sub(2);
    let suffix = s.get(suffix_at..).unwrap_or_default();
    let (s, meridiem) = if suffix.eq_ignore_ascii_case("am") {
        (s[..suffix_at].trim_end(), Some(false))
    } else if suffix.eq_ignore_ascii_case("pm") {
        (s[..suffix_at].trim_end(), Some(true))
    } else {
        (s, None)
    };
    let (h, m) = match s.split_once([':', '.']) {
        Some((h, m)) if m.len() == 2 => (h, m),
        Some(_) => return None,
        None if s.len() <= 2 => (s, "0"),
        None if s.len() <= 4 => s.split_at_checked(s.len() - 2)?,
        None => return None,
    };
    if h.is_empty() || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
    match meridiem {
        Some(pm) if (1..=12).contains(&h) && m < 60 => Some((h % 12 + i64::from(pm) * 12) * 60 + m),
        Some(_) => None,
        None if h < 24 && m < 60 => Some(h * 60 + m),
        None => None,
    }
}

/// The day `days` after `now`'s: `Today`, `Tomorrow`, `Wednesday 26 November`.
pub fn day_ahead(now: i64, days: i64) -> String {
    let today = local(now);
    let d = days_from_civil(today.year, today.month, today.day) + days;
    match days {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        _ => {
            let c = local(local_at(now, days, 12 * 60));
            if c.year == today.year {
                format!("{} {} {}", weekday(d), c.day, month_name(c.month))
            } else {
                format!("{} {} {} {}", weekday(d), c.day, month_name(c.month), c.year)
            }
        }
    }
}

/// `hour`:00 local time next Monday (a week on, when `now` is a Monday).
pub fn next_monday_at(now: i64, hour: i64) -> i64 {
    // 1970-01-01 was a Thursday: day 4 was a Monday.
    let since_monday = (day_number(now) + 3).rem_euclid(7);
    days_ahead_at(now, 7 - since_monday, hour)
}

/// A time to come, for saying when something will be: `14:05` today,
/// `Tomorrow 09:00`, `Monday 1 December 09:00`.
pub fn ahead(ms: i64, now: i64) -> String {
    match day_number(ms) - day_number(now) {
        0 => clock(ms),
        days => format!("{} {}", day_ahead(now, days), clock(ms)),
    }
}

/// The local calendar day of `ms`, for telling whether two times fall on the same day.
pub fn day_number(ms: i64) -> i64 {
    let c = local(ms);
    days_from_civil(c.year, c.month, c.day)
}

/// A card's date and time functions (`{{DATE(2026-10-30T16:48:44Z, SHORT)}}`,
/// `{{TIME(2026-10-30T16:48:44Z)}}`) as the local date and time; Teams fills them in
/// the same way. Anything it can't read stays as it was.
pub fn card_functions(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(open) = rest.find("{{") {
        let Some(close) = rest[open..].find("}}").map(|c| open + c) else { break };
        out.push_str(&rest[..open]);
        let inner = &rest[open + 2..close];
        match card_function(inner) {
            Some(text) => out.push_str(&text),
            None => out.push_str(&rest[open..close + 2]),
        }
        rest = &rest[close + 2..];
    }
    out.push_str(rest);
    out
}

/// `DATE(<iso>[, COMPACT|SHORT|LONG])` or `TIME(<iso>)`.
fn card_function(f: &str) -> Option<String> {
    let (name, args) = f.trim().strip_suffix(')')?.split_once('(')?;
    let mut args = args.split(',').map(str::trim);
    let ms = parse_iso(args.next()?)?;
    let c = local(ms);
    let d = days_from_civil(c.year, c.month, c.day);
    match (name.trim(), args.next().unwrap_or("COMPACT")) {
        ("TIME", _) => Some(clock(ms)),
        ("DATE", "SHORT") => Some(format!("{}, {} {} {}", &weekday(d)[..3], c.day, month_name(c.month), c.year)),
        ("DATE", "LONG") => Some(format!("{}, {} {} {}", weekday(d), c.day, month_full(c.month), c.year)),
        ("DATE", "COMPACT") => Some(format!("{}/{}/{}", c.day, c.month, c.year)),
        _ => None,
    }
}

fn weekday(days: i64) -> &'static str {
    // 1970-01-01 was a Thursday.
    ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"][days.rem_euclid(7) as usize]
}

fn month_full(m: u32) -> &'static str {
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"]
        [(m.clamp(1, 12) - 1) as usize]
}

fn month_name(m: u32) -> &'static str {
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][(m.clamp(1, 12) - 1) as usize]
}

#[cfg(test)]
mod tests {

    #[test]
    fn tomorrow_morning_is_the_next_local_day() {
        let now = now_ms();
        let at = tomorrow_at(now, 8);
        assert_eq!(day_number(at), day_number(now) + 1);
        assert_eq!(minutes_of_day(at), 8 * 60);
    }

    #[test]
    fn reads_times_as_typed() {
        for (typed, minutes) in [
            ("9", 540),
            ("09:30", 570),
            ("9.30", 570),
            ("930", 570),
            ("1745", 1065),
            (" 0 ", 0),
            ("23:59", 1439),
            ("2:30 PM", 870),
            ("12:00 AM", 0),
            ("12:00 PM", 720),
            ("2:30 am", 150),
            ("9:30pm", 1290),
        ] {
            assert_eq!(parse_clock(typed), Some(minutes), "{typed}");
        }
        for typed in ["", "24", "9:3", "12:60", "abc", "12345", ":30", "13:00 PM", "0:30 AM", "9é", "午"] {
            assert_eq!(parse_clock(typed), None, "{typed}");
        }
    }

    #[test]
    fn local_times_land_on_their_day() {
        let now = now_ms();
        let at = local_at(now, 3, 17 * 60 + 45);
        assert_eq!(day_number(at), day_number(now) + 3);
        assert_eq!(minutes_of_day(at), 17 * 60 + 45);
        assert_eq!(day_ahead(now, 0), "Today");
        assert_eq!(day_ahead(now, 1), "Tomorrow");
        assert!(ahead(at, now).starts_with(&day_ahead(now, 3)));
    }

    #[test]
    fn next_monday_is_a_monday_within_a_week() {
        let now = now_ms();
        let at = next_monday_at(now, 9);
        let days = day_number(at) - day_number(now);
        assert!((1..=7).contains(&days), "{days}");
        assert_eq!((day_number(at) + 3).rem_euclid(7), 0);
        assert_eq!(minutes_of_day(at), 9 * 60);
        assert!(ahead(at, now).starts_with(if days == 1 { "Tomorrow" } else { "Monday" }));
        assert_eq!(ahead(now, now), clock(now));
    }

    use super::*;

    #[test]
    fn parses_iso_times() {
        assert_eq!(parse_iso("2026-10-29T20:00:00Z"), Some(1_793_304_000_000));
        assert_eq!(parse_iso("2026-10-29T20:00:00.5Z"), Some(1_793_304_000_500));
        assert_eq!(parse_iso("2026-10-29T20:00:00.1234567Z"), Some(1_793_304_000_123));
        assert_eq!(parse_iso("2026-10-29T21:00:00+01:00"), Some(1_793_304_000_000));
        assert_eq!(parse_iso("garbage"), None);
    }

    #[test]
    fn knows_the_weekday() {
        assert_eq!(weekday(days_from_civil(2026, 10, 30)), "Friday");
        assert_eq!(civil(1_793_304_000), Civil { year: 2026, month: 10, day: 29, hour: 20, minute: 0 });
    }

    #[test]
    fn fills_card_functions() {
        // Noon UTC: the same day in nearly every time zone.
        let at = "2026-10-30T12:00:00Z";
        let time = clock(parse_iso(at).unwrap());
        assert_eq!(card_functions(&format!("{{{{DATE({at}, SHORT)}}}} {{{{TIME({at})}}}}")), format!("Fri, 30 Oct 2026 {time}"));
        assert_eq!(card_functions(&format!("{{{{DATE({at}, LONG)}}}}")), "Friday, 30 October 2026");
        assert_eq!(card_functions(&format!("{{{{DATE({at})}}}}")), "30/10/2026");
        assert_eq!(card_functions("{{NAME(x)}} and {{"), "{{NAME(x)}} and {{");
    }
}
