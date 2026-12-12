//! Natural planning date and clock parser ported from Tessera v1.
//!
//! Civil dates and clock labels only: `context_date` supplies "today"
//! independently of host clocks and timezones.

use crate::error::{Result, validation};

const MONTH_STARTS: [i64; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
const WEEKDAYS: [&str; 7] = [
    "sunday",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
];
const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanKind {
    Scheduled,
    Deadline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedDate {
    pub date: Option<String>,
    pub time: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPlan {
    pub kind: PlanKind,
    pub date: Option<String>,
    pub time: Option<String>,
}

#[derive(Debug, Clone, Copy)]
struct CivilDate {
    year: i64,
    month: i64,
    day: i64,
}

fn is_leap_year(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn month_days(year: i64, month: i64) -> i64 {
    match month {
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn days_before_year(year: i64) -> i64 {
    let prev = year - 1;
    prev * 365 + prev / 4 - prev / 100 + prev / 400
}

fn ordinal(date: CivilDate) -> i64 {
    let leap = i64::from(date.month > 2 && is_leap_year(date.year));
    days_before_year(date.year) + MONTH_STARTS[(date.month - 1) as usize] + leap + date.day
}

fn last_day() -> i64 {
    days_before_year(10_000)
}

fn parse_iso_civil(value: &str) -> Option<CivilDate> {
    let bytes = value.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes[..4].iter().all(u8::is_ascii_digit)
        || !bytes[5..7].iter().all(u8::is_ascii_digit)
        || !bytes[8..10].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let year: i64 = value[..4].parse().ok()?;
    let month: i64 = value[5..7].parse().ok()?;
    let day: i64 = value[8..10].parse().ok()?;
    if year < 1 || !(1..=12).contains(&month) || day < 1 || day > month_days(year, month) {
        return None;
    }
    Some(CivilDate { year, month, day })
}

fn format_ordinal(day: i64) -> String {
    let mut year = 1_i64;
    let mut end = 10_000_i64;
    while year + 1 < end {
        let mid = (year + end) / 2;
        if days_before_year(mid) < day {
            year = mid;
        } else {
            end = mid;
        }
    }
    let mut remaining = day - days_before_year(year);
    let mut month = 1_i64;
    loop {
        let len = month_days(year, month);
        if remaining <= len {
            break;
        }
        remaining -= len;
        month += 1;
    }
    format!("{year:04}-{month:02}-{remaining:02}")
}

fn parse_clock_token(token: &str) -> Result<String> {
    if let Some(rest) = token
        .strip_suffix("am")
        .or_else(|| token.strip_suffix("pm"))
    {
        let is_pm = token.ends_with("pm");
        let (hour_str, min_str) = match rest.split_once(':') {
            Some((h, m)) => {
                if m.len() != 2 || !m.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(validation(
                        "Use a time from 00:00 to 23:59, or a time such as 9am or 3:30pm.",
                    ));
                }
                (h, m)
            }
            None => (rest, "00"),
        };
        if !(1..=2).contains(&hour_str.len()) || !hour_str.bytes().all(|b| b.is_ascii_digit()) {
            return Err(validation(
                "Use a time from 00:00 to 23:59, or a time such as 9am or 3:30pm.",
            ));
        }
        let raw_hour: u8 = hour_str.parse().unwrap_or(99);
        let minute: u8 = min_str.parse().unwrap_or(99);
        if !(1..=12).contains(&raw_hour) || minute > 59 {
            return Err(validation(
                "Use a time from 00:00 to 23:59, or a time such as 9am or 3:30pm.",
            ));
        }
        let hour = (raw_hour % 12) + if is_pm { 12 } else { 0 };
        return Ok(format!("{hour:02}:{minute:02}"));
    }

    if let Some((hour_str, min_str)) = token.split_once(':')
        && (1..=2).contains(&hour_str.len())
        && min_str.len() == 2
        && hour_str.bytes().all(|b| b.is_ascii_digit())
        && min_str.bytes().all(|b| b.is_ascii_digit())
    {
        let hour: u8 = hour_str.parse().unwrap_or(99);
        let minute: u8 = min_str.parse().unwrap_or(99);
        if hour <= 23 && minute <= 59 {
            return Ok(format!("{hour:02}:{minute:02}"));
        }
    }

    Err(validation(
        "Use a time from 00:00 to 23:59, or a time such as 9am or 3:30pm.",
    ))
}

fn looks_like_clock_token(token: &str) -> bool {
    token.contains(':') || token.ends_with("am") || token.ends_with("pm")
}

fn match_month(name: &str) -> Option<i64> {
    MONTHS
        .iter()
        .position(|&m| m == name || &m[..3] == name || (m == "september" && name == "sept"))
        .map(|i| (i + 1) as i64)
}

fn match_weekday(name: &str) -> Option<i64> {
    WEEKDAYS
        .iter()
        .position(|&d| d == name || &d[..3] == name)
        .map(|i| i as i64)
}

fn parse_named_month(tokens: &[&str], context: CivilDate, base: i64) -> Option<Result<String>> {
    if tokens.len() != 2 && tokens.len() != 3 {
        return None;
    }
    let (month_tok, day_tok) = if tokens[0].bytes().all(|b| b.is_ascii_alphabetic())
        && tokens[1].bytes().all(|b| b.is_ascii_digit())
    {
        (tokens[0], tokens[1])
    } else if tokens[0].bytes().all(|b| b.is_ascii_digit())
        && tokens[1].bytes().all(|b| b.is_ascii_alphabetic())
    {
        (tokens[1], tokens[0])
    } else {
        return None;
    };

    if !(1..=2).contains(&day_tok.len()) {
        return None;
    }

    let explicit_year = if let Some(&year_tok) = tokens.get(2) {
        if year_tok.len() != 4 || !year_tok.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(year_tok.parse::<i64>().ok()?)
    } else {
        None
    };

    let Some(month) = match_month(month_tok) else {
        return Some(Err(validation("Use a full or abbreviated month name.")));
    };
    let day: i64 = day_tok.parse().unwrap_or(0);
    if day < 1 || day > month_days(2000, month) {
        return Some(Err(validation("Enter a valid calendar date.")));
    }

    let year = if let Some(y) = explicit_year {
        if y < 1 || day > month_days(y, month) {
            return Some(Err(validation("Enter a valid calendar date.")));
        }
        y
    } else {
        let mut y = context.year;
        while y <= 9999
            && (day > month_days(y, month)
                || ordinal(CivilDate {
                    year: y,
                    month,
                    day,
                }) < base)
        {
            y += 1;
        }
        y
    };
    if year > 9999 {
        return Some(Err(validation(
            "Choose a date from 0001-01-01 to 9999-12-31.",
        )));
    }
    Some(Ok(format_ordinal(ordinal(CivilDate { year, month, day }))))
}

/// Parses an optional leading `by`/`due` deadline prefix followed by a task date.
pub fn parse_plan_date(input: &str, context_date: &str) -> Result<ParsedPlan> {
    let mut text = input.trim();
    if let Some(stripped) = text.strip_prefix('@') {
        text = stripped.trim();
    }
    let lower = text.to_ascii_lowercase();
    let (kind, rest) = if let Some(tail) = lower.strip_prefix("by ") {
        (PlanKind::Deadline, tail)
    } else if let Some(tail) = lower.strip_prefix("due ") {
        (PlanKind::Deadline, tail)
    } else {
        (PlanKind::Scheduled, text)
    };
    let parsed = parse_task_date(rest, context_date)?;
    Ok(ParsedPlan {
        kind,
        date: parsed.date,
        time: parsed.time,
    })
}

/// Parses a human-entered date/time string against `context_date` (`YYYY-MM-DD`).
pub fn parse_task_date(input: &str, context_date: &str) -> Result<ParsedDate> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(ParsedDate {
            date: None,
            time: None,
        });
    }
    let text = if let Some(rest) = trimmed.strip_prefix('@') {
        let rest = rest.trim();
        if rest.is_empty() {
            return Err(validation("Enter a date after @."));
        }
        rest
    } else {
        trimmed
    };

    let normalized = text
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut tokens: Vec<&str> = normalized.split(' ').collect();

    let mut time: Option<String> = None;
    if let Some(&last) = tokens.last()
        && looks_like_clock_token(last)
    {
        time = Some(parse_clock_token(last)?);
        tokens.pop();
    }

    let context = parse_iso_civil(context_date)
        .ok_or_else(|| validation("The context date must be a valid YYYY-MM-DD date."))?;

    if tokens.is_empty() {
        return Ok(ParsedDate {
            date: Some(context_date.to_owned()),
            time,
        });
    }

    if tokens.len() == 1
        && tokens[0].len() == 10
        && tokens[0].as_bytes()[4] == b'-'
        && tokens[0].as_bytes()[7] == b'-'
        && tokens[0][..4].bytes().all(|b| b.is_ascii_digit())
        && tokens[0][5..7].bytes().all(|b| b.is_ascii_digit())
        && tokens[0][8..10].bytes().all(|b| b.is_ascii_digit())
    {
        return if parse_iso_civil(tokens[0]).is_some() {
            Ok(ParsedDate {
                date: Some(tokens[0].to_owned()),
                time,
            })
        } else {
            Err(validation("Enter a valid calendar date."))
        };
    }

    let base = ordinal(context);

    if let Some(res) = parse_named_month(&tokens, context, base) {
        return Ok(ParsedDate {
            date: Some(res?),
            time,
        });
    }

    let offset: i64 = match tokens.as_slice() {
        ["today"] => 0,
        ["tomorrow"] => 1,
        ["yesterday"] => -1,
        [compact] if compact.starts_with('+') && compact.len() >= 3 => {
            let unit = compact.as_bytes()[compact.len() - 1];
            let digits = &compact[1..compact.len() - 1];
            if !digits.bytes().all(|b| b.is_ascii_digit()) || !matches!(unit, b'd' | b'w' | b'm') {
                return Err(validation(
                    "Use YYYY-MM-DD, a month and day, today, tomorrow, yesterday, a weekday, +Nd/+Nw/+Nm, or in N days/weeks/months.",
                ));
            }
            let count: i64 = digits
                .parse()
                .map_err(|_| validation("Choose a date from 0001-01-01 to 9999-12-31."))?;
            if unit == b'm' {
                return Ok(ParsedDate {
                    date: Some(add_months_clamped(context, count)?),
                    time,
                });
            }
            let factor = if unit == b'w' { 7_i64 } else { 1_i64 };
            count
                .checked_mul(factor)
                .ok_or_else(|| validation("Choose a date from 0001-01-01 to 9999-12-31."))?
        }
        ["in", digits, unit] if digits.bytes().all(|b| b.is_ascii_digit()) => {
            let count: i64 = digits
                .parse()
                .map_err(|_| validation("Choose a date from 0001-01-01 to 9999-12-31."))?;
            match *unit {
                "day" | "days" => count,
                "week" | "weeks" => count
                    .checked_mul(7)
                    .ok_or_else(|| validation("Choose a date from 0001-01-01 to 9999-12-31."))?,
                "month" | "months" => {
                    return Ok(ParsedDate {
                        date: Some(add_months_clamped(context, count)?),
                        time,
                    });
                }
                _ => {
                    return Err(validation(
                        "Use YYYY-MM-DD, a month and day, today, tomorrow, yesterday, a weekday, +Nd/+Nw/+Nm, or in N days/weeks/months.",
                    ));
                }
            }
        }
        ["next", name] => {
            let Some(weekday) = match_weekday(name) else {
                return Err(validation(
                    "Use YYYY-MM-DD, a month and day, today, tomorrow, yesterday, a weekday, +Nd/+Nw/+Nm, or in N days/weeks/months.",
                ));
            };
            7 - (((base % 7) + 6) % 7) + ((weekday + 6) % 7)
        }
        [name] => {
            let Some(weekday) = match_weekday(name) else {
                return Err(validation(
                    "Use YYYY-MM-DD, a month and day, today, tomorrow, yesterday, a weekday, +Nd/+Nw/+Nm, or in N days/weeks/months.",
                ));
            };
            (weekday - (base % 7) + 7) % 7
        }
        _ => {
            return Err(validation(
                "Use YYYY-MM-DD, a month and day, today, tomorrow, yesterday, a weekday, +Nd/+Nw/+Nm, or in N days/weeks/months.",
            ));
        }
    };

    let target = base
        .checked_add(offset)
        .ok_or_else(|| validation("Choose a date from 0001-01-01 to 9999-12-31."))?;
    if target < 1 || target > last_day() {
        return Err(validation("Choose a date from 0001-01-01 to 9999-12-31."));
    }
    Ok(ParsedDate {
        date: Some(format_ordinal(target)),
        time,
    })
}

fn add_months_clamped(context: CivilDate, months: i64) -> Result<String> {
    let target = (context.year * 12 + context.month - 1)
        .checked_add(months)
        .ok_or_else(|| validation("Choose a date from 0001-01-01 to 9999-12-31."))?;
    let year = target / 12;
    let month = (target % 12) + 1;
    if !(1..=9999).contains(&year) {
        return Err(validation("Choose a date from 0001-01-01 to 9999-12-31."));
    }
    let day = context.day.min(month_days(year, month));
    Ok(format_ordinal(ordinal(CivilDate { year, month, day })))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTX: &str = "2026-10-03";

    fn ok_date(date: &str, time: Option<&str>) -> ParsedDate {
        ParsedDate {
            date: Some(date.to_owned()),
            time: time.map(str::to_owned),
        }
    }

    #[test]
    fn blank_clears_and_unfinished_prefix_fails() {
        assert_eq!(
            parse_task_date("", CTX).unwrap(),
            ParsedDate {
                date: None,
                time: None
            }
        );
        assert_eq!(
            parse_task_date(" \t\n ", "not a context").unwrap(),
            ParsedDate {
                date: None,
                time: None
            }
        );
        for bad in ["@", "@ ", "@@today"] {
            assert!(parse_task_date(bad, CTX).is_err(), "{bad}");
        }
    }

    #[test]
    fn iso_and_friendly_offsets() {
        for (input, date) in [
            ("2027-01-02", "2027-01-02"),
            ("today", "2026-10-03"),
            ("tomorrow", "2026-10-04"),
            ("yesterday", "2026-10-02"),
            ("+0d", "2026-10-03"),
            ("+4d", "2026-10-07"),
            ("+2w", "2026-10-17"),
            ("in 1 day", "2026-10-04"),
            ("in 10 days", "2026-10-13"),
            ("in 1 week", "2026-10-10"),
            ("in 3 weeks", "2026-10-24"),
        ] {
            assert_eq!(parse_task_date(input, CTX).unwrap(), ok_date(date, None));
            assert_eq!(
                parse_task_date(&format!(" @ {}  ", input.to_uppercase()), CTX).unwrap(),
                ok_date(date, None)
            );
            assert_eq!(
                parse_task_date(&format!("@{input} 09:05"), CTX).unwrap(),
                ok_date(date, Some("09:05"))
            );
        }
        assert_eq!(
            parse_task_date(" IN   2   WEEKS ", CTX).unwrap(),
            ok_date("2026-10-17", None)
        );
    }

    #[test]
    fn month_presets_clamp_and_cross_years() {
        for (input, from, date) in [
            ("+1m", "2026-01-31", "2026-02-28"),
            ("+1m", "2028-01-31", "2028-02-29"),
            ("+3m", "2026-10-12", "2027-01-12"),
            ("in 3 months", "2026-11-30", "2027-02-28"),
        ] {
            assert_eq!(parse_task_date(input, from).unwrap(), ok_date(date, None));
        }
        assert!(parse_task_date("+1m", "9999-12-01").is_err());
    }

    #[test]
    fn weekdays_and_monday_start_next_week() {
        for (weekday, bare, next) in [
            ("Saturday", "2026-10-03", "2026-10-10"),
            ("Sunday", "2026-10-04", "2026-10-11"),
            ("Monday", "2026-10-05", "2026-10-05"),
            ("Tuesday", "2026-10-06", "2026-10-06"),
            ("Wednesday", "2026-10-07", "2026-10-07"),
            ("Thursday", "2026-10-08", "2026-10-08"),
            ("Friday", "2026-10-09", "2026-10-09"),
        ] {
            assert_eq!(parse_task_date(weekday, CTX).unwrap(), ok_date(bare, None));
            assert_eq!(
                parse_task_date(&weekday[..3], CTX).unwrap(),
                ok_date(bare, None)
            );
            assert_eq!(
                parse_task_date(&format!("next {weekday}"), CTX).unwrap(),
                ok_date(next, None)
            );
            assert_eq!(
                parse_task_date(&format!("@next {} 23:59", &weekday[..3]), CTX).unwrap(),
                ok_date(next, Some("23:59"))
            );
        }
        assert_eq!(
            parse_task_date("next mon", "2026-10-05").unwrap(),
            ok_date("2026-10-12", None)
        );
        assert_eq!(
            parse_task_date("next mon", "2026-10-11").unwrap(),
            ok_date("2026-10-12", None)
        );
        assert_eq!(
            parse_task_date("next sun", "2026-10-05").unwrap(),
            ok_date("2026-10-18", None)
        );
    }

    #[test]
    fn named_months_and_leap_year_resolution() {
        for (input, from, date) in [
            ("oct 12", CTX, "2026-10-12"),
            ("12 oct", "2026-10-13", "2027-10-12"),
            ("sept 12", "2027-01-01", "2027-09-12"),
            ("  12   OCTOBER  2027  ", CTX, "2027-10-12"),
            ("feb 29", "2026-01-01", "2028-02-29"),
            ("feb 29", "2028-03-01", "2032-02-29"),
            ("feb 29", "2096-03-01", "2104-02-29"),
            ("jan 1 0001", CTX, "0001-01-01"),
            ("dec 31", "9999-12-31", "9999-12-31"),
        ] {
            assert_eq!(parse_task_date(input, from).unwrap(), ok_date(date, None));
        }
        for bad in [
            "feb 30",
            "feb 29 2027",
            "29 february 1900",
            "feb 29 2100",
            "apr 31",
            "oct 0",
            "oct 32",
            "oct 12 0000",
            "oct 12 10000",
            "octo 12",
            "12 oct 27",
        ] {
            assert!(parse_task_date(bad, CTX).is_err(), "{bad}");
        }
    }

    #[test]
    fn times_and_deadline_prefixes() {
        for (input, time) in [
            ("9am", "09:00"),
            ("3pm", "15:00"),
            ("3:30pm", "15:30"),
            ("12pm", "12:00"),
            ("12am", "00:00"),
            ("12:30am", "00:30"),
            ("9:30", "09:30"),
            ("0:00", "00:00"),
            ("23:59", "23:59"),
        ] {
            assert_eq!(
                parse_task_date(input, CTX).unwrap(),
                ok_date(CTX, Some(time))
            );
            assert_eq!(
                parse_task_date(&format!("fri {input}"), CTX).unwrap(),
                ok_date("2026-10-09", Some(time))
            );
        }
        for bad in [
            "09:3",
            "24:00",
            "12:60",
            "-1:00",
            "001:00",
            "09:30:00",
            "09:30Z",
            "0am",
            "13pm",
            "3:60pm",
            "12:30 13:30",
            "3 pm",
        ] {
            assert!(parse_task_date(bad, CTX).is_err(), "{bad}");
        }

        let plan = parse_plan_date("@by oct 12 3pm", CTX).unwrap();
        assert_eq!(plan.kind, PlanKind::Deadline);
        assert_eq!(plan.date.as_deref(), Some("2026-10-12"));
        assert_eq!(plan.time.as_deref(), Some("15:00"));

        let sched = parse_plan_date("due fri", CTX).unwrap();
        assert_eq!(sched.kind, PlanKind::Deadline);
        assert_eq!(sched.date.as_deref(), Some("2026-10-09"));
    }

    #[test]
    fn boundaries_and_invalid_context() {
        assert_eq!(
            parse_task_date("+3652058d", "0001-01-01").unwrap(),
            ok_date("9999-12-31", None)
        );
        assert!(parse_task_date("+3652059d", "0001-01-01").is_err());
        assert!(parse_task_date("yesterday", "0001-01-01").is_err());
        assert!(parse_task_date("tomorrow", "9999-12-31").is_err());
        assert!(parse_task_date("today", "2026-02-29").is_err());
    }
}
