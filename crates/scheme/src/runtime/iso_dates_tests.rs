//! The ISO-8601 primitives: real instants and offsets, the round trip, and
//! every form refused.

use super::*;
use proptest::prelude::*;

#[test]
fn instants_with_offsets_name_the_same_second() {
    let utc = instant_seconds("2026-11-28T15:00:00Z").unwrap();
    assert_eq!(utc, 1_795_878_000);
    assert_eq!(instant_seconds("2026-11-28T16:00:00+01:00").unwrap(), utc);
    assert_eq!(instant_seconds("2026-11-28T10:00:00-05:00").unwrap(), utc);
    // A fraction is floored, not rounded.
    assert_eq!(instant_seconds("2026-11-28T15:00:00.999Z").unwrap(), utc);
    // A full date is midnight UTC.
    assert_eq!(
        instant_seconds("2026-11-28").unwrap(),
        instant_seconds("2026-11-28T00:00:00Z").unwrap()
    );
    assert_eq!(instant_seconds("1970-01-01T00:00:00Z").unwrap(), 0);
}

#[test]
fn ambiguous_or_invalid_instants_are_refused() {
    for s in [
        "2026-11-28T15:00:00", // no offset: depends on where it is read
        "2026-02-30",
        "2026-13-01T00:00:00Z",
        "28/11/2026",
        "2026-11-28 15:00",
        "",
        "2026-11-28T25:00:00Z",
    ] {
        assert!(instant_seconds(s).is_err(), "{s:?} must be refused");
    }
}

#[test]
fn durations_count_seconds() {
    for (s, want) in [
        ("PT0S", 0),
        ("PT45S", 45),
        ("PT1H30M", 5_400),
        ("P1D", 86_400),
        ("P1W", 604_800),
        ("P30D", 2_592_000),
        ("P1DT2H3M4S", 86_400 + 7_200 + 180 + 4),
        ("P2W1D", 2 * 604_800 + 86_400),
    ] {
        assert_eq!(duration_seconds(s).unwrap(), want, "{s}");
    }
}

#[test]
fn calendar_or_malformed_durations_are_refused() {
    for s in [
        "P1Y",
        "P1M",
        "P1Y2M",
        "PT",
        "P",
        "",
        "P1DT",
        "PT1.5S",
        "-P1D",
        "1D",
        "P1H",
        "PT1D",
        "PT1M1H",
        "PT1S1S",
        "PTS",
        "P99999999999999999999D",
        // Fits an i64, but overflows once multiplied by 86400.
        "P200000000000000D",
    ] {
        assert!(duration_seconds(s).is_err(), "{s:?} must be refused");
    }
}

proptest! {
    /// Formatting then parsing is the identity on every second from 1970
    /// to 2100.
    #[test]
    fn format_then_parse_is_the_identity(n in 0i64..4_102_444_800) {
        let s = seconds_instant(n).unwrap();
        prop_assert!(s.ends_with('Z') && s.len() == 20, "{}", s);
        prop_assert_eq!(instant_seconds(&s).unwrap(), n);
    }
}

#[test]
fn the_scheme_primitives_answer_as_documented() {
    let mut rt = crate::runtime::SchemeRuntime::new().unwrap();
    assert_eq!(
        rt.eval(r#"(iso8601->seconds "2026-11-28T16:00:00+01:00")"#)
            .unwrap(),
        "1795878000"
    );
    assert_eq!(
        rt.eval("(seconds->iso8601 1795878000)").unwrap(),
        "2026-11-28T15:00:00Z"
    );
    // An expiry a validity period after collection, compared as integers.
    assert_eq!(
        rt.eval(
            r#"(< (+ (iso8601->seconds "2026-11-01") (iso8601-duration->seconds "P30D"))
                  (iso8601->seconds "2026-12-01T00:00:01Z"))"#
        )
        .unwrap(),
        "#t"
    );
    assert!(rt
        .eval(r#"(iso8601->seconds "2026-11-28T15:00:00")"#)
        .is_err());
    assert!(rt.eval(r#"(iso8601-duration->seconds "P1M")"#).is_err());
}
