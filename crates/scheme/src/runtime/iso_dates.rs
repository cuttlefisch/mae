//! ISO-8601 instants and durations as integer seconds, so observations can
//! carry `collected` and `expires` (OSCAL-style) and Scheme can compare and
//! add them with plain integer arithmetic.
//!
//! - `(iso8601->seconds STR)`: an RFC 3339 date-time with `Z` or an explicit
//!   offset (`2026-11-28T16:00:00+01:00`), or a full date (`2026-11-28`,
//!   midnight UTC), to Unix seconds. A fraction is floored. A time without
//!   an offset is refused: which instant it names depends on where it is
//!   read.
//! - `(seconds->iso8601 N)`: Unix seconds to `YYYY-MM-DDTHH:MM:SSZ`.
//! - `(iso8601-duration->seconds STR)`: `PnW` or `PnDTnHnMnS` (integers; a
//!   day is 86400 s). Years and months are refused: their length depends on
//!   the calendar date they start from.

use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};

use crate::lisp_error::{Arity, LispError};
use crate::permission::tier;
use crate::value::Value;
use crate::vm::Vm;

/// Unix seconds of an RFC 3339 date-time (with offset) or a full date.
pub fn instant_seconds(s: &str) -> Result<i64, String> {
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Ok(t.timestamp());
    }
    if s.len() == 10 {
        if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
            return Ok(d
                .and_hms_opt(0, 0, 0)
                .expect("midnight")
                .and_utc()
                .timestamp());
        }
    }
    Err(format!(
        "not an RFC 3339 date-time with an offset, or a YYYY-MM-DD date: {s:?}"
    ))
}

/// `YYYY-MM-DDTHH:MM:SSZ` for Unix seconds `n`.
pub fn seconds_instant(n: i64) -> Result<String, String> {
    DateTime::<Utc>::from_timestamp(n, 0)
        .map(|t| t.to_rfc3339_opts(SecondsFormat::Secs, true))
        .ok_or_else(|| format!("{n} is out of range for a date"))
}

/// Seconds in an ISO-8601 duration: `PnW` or `PnDTnHnMnS`, integers only.
pub fn duration_seconds(s: &str) -> Result<i64, String> {
    let bad = || format!("not a PnW or PnDTnHnMnS duration (no years or months): {s:?}");
    let rest = s.strip_prefix('P').ok_or_else(bad)?;
    if rest.is_empty() {
        return Err(bad());
    }
    let (date, time) = match rest.split_once('T') {
        Some((_, "")) => return Err(bad()),
        Some((d, t)) => (d, Some(t)),
        None => (rest, None),
    };
    let mut total: i64 = 0;
    // Each part: digits, then its designator, in this order, at most once.
    let mut take = |part: &str, units: &[(char, i64)]| -> Result<(), String> {
        let mut digits = String::new();
        let mut next = 0;
        for c in part.chars() {
            if c.is_ascii_digit() {
                digits.push(c);
                continue;
            }
            let Some(pos) = units[next..].iter().position(|(u, _)| *u == c) else {
                return Err(bad());
            };
            if digits.is_empty() {
                return Err(bad());
            }
            let n: i64 = digits.parse().map_err(|_| bad())?;
            let secs = n.checked_mul(units[next + pos].1).ok_or_else(bad)?;
            total = total.checked_add(secs).ok_or_else(bad)?;
            digits.clear();
            next += pos + 1;
        }
        if digits.is_empty() {
            Ok(())
        } else {
            Err(bad())
        }
    };
    take(date, &[('W', 604_800), ('D', 86_400)])?;
    if let Some(t) = time {
        take(t, &[('H', 3_600), ('M', 60), ('S', 1)])?;
    }
    Ok(total)
}

/// Register the three ISO-8601 primitives.
pub(super) fn register_iso_date_fns(vm: &mut Vm) {
    let err = |who: &str, e: String| LispError::internal(format!("{who}: {e}"));
    vm.register_fn(
        "iso8601->seconds",
        "Unix seconds of an RFC 3339 date-time with Z or an offset, or of a YYYY-MM-DD date \
         (midnight UTC); a fraction is floored. A time without an offset is refused.",
        Arity::Fixed(1),
        tier::PURE,
        move |args: &[Value]| {
            instant_seconds(args[0].as_str()?)
                .map(Value::Int)
                .map_err(|e| err("iso8601->seconds", e))
        },
    );
    vm.register_fn(
        "seconds->iso8601",
        "Unix seconds as an RFC 3339 UTC date-time: YYYY-MM-DDTHH:MM:SSZ.",
        Arity::Fixed(1),
        tier::PURE,
        move |args: &[Value]| {
            seconds_instant(args[0].as_int()?)
                .map(Value::string)
                .map_err(|e| err("seconds->iso8601", e))
        },
    );
    vm.register_fn(
        "iso8601-duration->seconds",
        "Seconds in an ISO-8601 duration, PnW or PnDTnHnMnS with integers (a day is 86400 s). \
         Years and months are refused: their length depends on the date they start from.",
        Arity::Fixed(1),
        tier::PURE,
        move |args: &[Value]| {
            duration_seconds(args[0].as_str()?)
                .map(Value::Int)
                .map_err(|e| err("iso8601-duration->seconds", e))
        },
    );
}

#[cfg(test)]
#[path = "iso_dates_tests.rs"]
mod tests;
