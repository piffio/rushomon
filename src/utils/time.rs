/// Get current Unix timestamp in seconds.
/// Uses JavaScript Date API in Wasm/Workers environment.
/// Falls back to `SystemTime` for native tests.
#[must_use]
pub fn now_timestamp() -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        use worker::js_sys;
        let now_ms = js_sys::Date::now();
        (now_ms / 1000.0) as i64
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs() as i64)
    }
}

/// Start of the next calendar month (the 1st at 00:00:00 UTC) after `now`.
///
/// Monthly usage counters reset at this instant. December rolls over to
/// January of the following year.
#[must_use]
pub fn start_of_next_month_utc(
    now: chrono::DateTime<chrono::Utc>,
) -> chrono::DateTime<chrono::Utc> {
    use chrono::{Datelike, TimeZone};

    let (year, month) = if now.month() == 12 {
        (now.year() + 1, 1)
    } else {
        (now.year(), now.month() + 1)
    };
    // The 1st of any month at midnight UTC always exists and is unambiguous.
    chrono::Utc
        .with_ymd_and_hms(year, month, 1, 0, 0, 0)
        .single()
        .unwrap_or(chrono::DateTime::<chrono::Utc>::MAX_UTC)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone, Utc};

    fn utc(y: i32, m: u32, d: u32, h: u32, min: u32, s: u32) -> chrono::DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, h, min, s).unwrap()
    }

    #[test]
    fn test_start_of_next_month_mid_year() {
        assert_eq!(
            start_of_next_month_utc(utc(2026, 7, 15, 12, 0, 0)),
            utc(2026, 8, 1, 0, 0, 0)
        );
    }

    #[test]
    fn test_start_of_next_month_december_rolls_over_year() {
        assert_eq!(
            start_of_next_month_utc(utc(2026, 12, 3, 19, 31, 0)),
            utc(2027, 1, 1, 0, 0, 0)
        );
        assert_eq!(
            start_of_next_month_utc(utc(2026, 12, 31, 23, 59, 59)),
            utc(2027, 1, 1, 0, 0, 0)
        );
    }

    #[test]
    fn test_start_of_next_month_at_reset_instant() {
        assert_eq!(
            start_of_next_month_utc(utc(2027, 1, 1, 0, 0, 0)),
            utc(2027, 2, 1, 0, 0, 0)
        );
    }

    #[test]
    fn test_start_of_next_month_is_always_in_the_future() {
        // Every hour across a leap year and the following year boundary.
        let mut t = utc(2028, 1, 1, 0, 0, 0);
        let end = utc(2029, 1, 2, 0, 0, 0);
        while t < end {
            let next = start_of_next_month_utc(t);
            assert!(next > t, "{next} is not after {t}");
            assert!(
                next - t <= Duration::days(31),
                "{next} is too far after {t}"
            );
            t += Duration::hours(1);
        }
    }

    #[test]
    fn test_now_timestamp_returns_positive() {
        let timestamp = now_timestamp();
        assert!(timestamp > 0);
    }

    #[test]
    fn test_now_timestamp_is_reasonable() {
        let timestamp = now_timestamp();
        // Should be after 2020-01-01 (1577836800) and before 2030-01-01 (1893456000)
        assert!(timestamp > 1577836800);
        assert!(timestamp < 1893456000);
    }

    #[test]
    fn test_now_timestamp_increases() {
        let ts1 = now_timestamp();
        std::thread::sleep(std::time::Duration::from_millis(10));
        let ts2 = now_timestamp();
        // Timestamps should be close (within 1 second for this test)
        assert!(ts2 >= ts1);
        assert!(ts2 - ts1 < 2);
    }
}
