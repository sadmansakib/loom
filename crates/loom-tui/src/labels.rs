//! Time labels shared by the Sessions and Compare screens, so one value
//! never has two spellings (wireframes: wall `00:21`, started `today 14:02`).

use chrono::{DateTime, Local, TimeZone};

/// Wall time as `mm:ss`, or `h:mm:ss` from one hour up; `—` when unknown.
pub(crate) fn wall_label(millis: Option<u64>) -> String {
    let Some(millis) = millis else {
        return "—".to_owned();
    };
    let secs = millis / 1_000;
    let (hours, minutes, seconds) = (secs / 3_600, (secs / 60) % 60, secs % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// `2031` as `2,031`, the wireframes' event-count spelling.
pub(crate) fn thousands(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// When a session started, in local time: `today 14:02`, `yesterday 09:12`,
/// otherwise `Dec 19 09:12`.
pub(crate) fn when_label(started_millis: u64) -> String {
    when_label_at(started_millis, Local::now().timestamp_millis(), &Local)
}

fn when_label_at<Tz: TimeZone>(started_millis: u64, now_millis: i64, zone: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let started: Option<DateTime<Tz>> = i64::try_from(started_millis)
        .ok()
        .and_then(|millis| zone.timestamp_millis_opt(millis).single());
    let now = zone.timestamp_millis_opt(now_millis).single();
    let (Some(started), Some(now)) = (started, now) else {
        return "—".to_owned();
    };
    let clock = started.format("%H:%M");
    match (now.date_naive() - started.date_naive()).num_days() {
        0 => format!("today {clock}"),
        1 => format!("yesterday {clock}"),
        _ => format!("{} {clock}", started.format("%b %d")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_time_is_mm_ss_and_h_mm_ss() {
        assert_eq!(wall_label(None), "—");
        assert_eq!(wall_label(Some(21_000)), "00:21");
        assert_eq!(wall_label(Some(127_000)), "02:07");
        assert_eq!(wall_label(Some(3_725_000)), "1:02:05");
    }

    #[test]
    fn thousands_groups_digits() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(2031), "2,031");
        assert_eq!(thousands(1_284_000), "1,284,000");
    }

    #[test]
    fn started_label_names_today_yesterday_then_the_date() {
        let utc = chrono::Utc;
        let at = |text: &str| {
            u64::try_from(
                chrono::DateTime::parse_from_rfc3339(text)
                    .unwrap()
                    .timestamp_millis(),
            )
            .unwrap()
        };
        let now = i64::try_from(at("2026-12-21T15:00:00Z")).unwrap();
        assert_eq!(
            when_label_at(at("2026-12-21T14:02:00Z"), now, &utc),
            "today 14:02"
        );
        assert_eq!(
            when_label_at(at("2026-12-20T09:12:00Z"), now, &utc),
            "yesterday 09:12"
        );
        assert_eq!(
            when_label_at(at("2026-12-10T09:12:00Z"), now, &utc),
            "Dec 10 09:12"
        );
    }
}
