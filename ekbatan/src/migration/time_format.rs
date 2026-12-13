//! Flyway's `TimeFormat`: how long a command took, as its log lines show it.

/// `MM:SS.mmms`, minutes counted on past 59.
pub(crate) fn format(millis: u128) -> String {
    let minutes = millis / 60_000;
    let seconds = (millis % 60_000) / 1000;
    let millis = millis % 1000;
    format!("{minutes:02}:{seconds:02}.{millis:03}s")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Flyway 4.2.0's `TimeFormatSmallTest.format`, case for case.
    #[test]
    fn time_format() {
        assert_eq!(format(1), "00:00.001s");
        assert_eq!(format(12), "00:00.012s");
        assert_eq!(format(123), "00:00.123s");
        assert_eq!(format(1234), "00:01.234s");
        assert_eq!(format(12345), "00:12.345s");
        assert_eq!(format(83456), "01:23.456s");
        assert_eq!(format(754567), "12:34.567s");
        assert_eq!(format(7425678), "123:45.678s");
    }
}
