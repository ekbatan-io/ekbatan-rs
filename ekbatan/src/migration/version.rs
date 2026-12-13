//! Flyway's `MigrationVersion`: a version as a file name writes it (`1`, `1.2`, `0001`,
//! `2026_12_13`), compared part by part as whole numbers of any size.

use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};

/// A migration's version. Its text is kept as written, `_` read as `.` (Flyway's display text,
/// what the history's `version` column holds); comparing reads the parts as numbers, so `1.0`
/// equals `1` and `001` equals `1`.
#[derive(Clone, Debug)]
pub(crate) struct MigrationVersion {
    kind: Kind,
    text: String,
    /// The parts with the trailing zero parts dropped (at least one part is kept).
    parts: Vec<Part>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    /// No version: an empty schema.
    Empty,
    Latest,
    Current,
    Next,
    Number,
}

/// One part, as Java's `BigInteger`: a sign and the digits without leading zeros (`0` for zero,
/// which has no sign).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Part {
    negative: bool,
    digits: String,
}

impl Part {
    /// `new BigInteger(text)`: an optional sign, then one or more digits.
    fn parse(text: &str) -> Option<Part> {
        let (negative, digits) = match text.as_bytes().first() {
            Some(b'-') => (true, &text[1..]),
            Some(b'+') => (false, &text[1..]),
            _ => (false, text),
        };
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let digits = digits.trim_start_matches('0');
        Some(if digits.is_empty() {
            Part::zero()
        } else {
            Part {
                negative,
                digits: digits.to_owned(),
            }
        })
    }

    fn zero() -> Part {
        Part {
            negative: false,
            digits: "0".to_owned(),
        }
    }

    fn is_zero(&self) -> bool {
        self.digits == "0"
    }

    fn compare(&self, other: &Part) -> Ordering {
        let magnitude = |a: &Part, b: &Part| {
            a.digits
                .len()
                .cmp(&b.digits.len())
                .then_with(|| a.digits.cmp(&b.digits))
        };
        match (self.negative, other.negative) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => magnitude(self, other),
            (true, true) => magnitude(other, self),
        }
    }
}

/// Flyway's message for a version that isn't one.
pub(crate) fn invalid_version(text: &str) -> String {
    format!("Version may only contain 0..9 and . (dot). Invalid version: {text}")
}

impl MigrationVersion {
    /// No version yet: Flyway's `EMPTY`, shown as `<< Empty Schema >>`.
    pub(crate) fn empty() -> MigrationVersion {
        MigrationVersion::special(Kind::Empty, "<< Empty Schema >>")
    }

    /// Flyway's `LATEST`: above every version.
    pub(crate) fn latest() -> MigrationVersion {
        MigrationVersion::special(Kind::Latest, "<< Latest Version >>")
    }

    fn special(kind: Kind, text: &str) -> MigrationVersion {
        MigrationVersion {
            kind,
            text: text.to_owned(),
            parts: Vec::new(),
        }
    }

    /// Flyway's `MigrationVersion.fromVersion`, as a setting reads it (`target`,
    /// `baselineVersion`): `latest`, `current` and `next` in any case are those versions;
    /// anything else is a number.
    pub(crate) fn from_setting(text: &str) -> Result<MigrationVersion, String> {
        if text.eq_ignore_ascii_case("current") {
            return Ok(MigrationVersion::special(
                Kind::Current,
                "<< Current Version >>",
            ));
        }
        if text.eq_ignore_ascii_case("next") {
            // Flyway builds `NEXT` on the number -3, which it compares by against a version.
            return Ok(MigrationVersion {
                parts: vec![Part {
                    negative: true,
                    digits: "3".to_owned(),
                }],
                ..MigrationVersion::special(Kind::Next, "<< Next Version >>")
            });
        }
        // `LATEST.getVersion()` is `Long.MAX_VALUE` written out: Flyway reads that as latest too.
        if text.eq_ignore_ascii_case("latest") || text == i64::MAX.to_string() {
            return Ok(MigrationVersion::latest());
        }
        MigrationVersion::parse(text)
    }

    /// A version as written in a file name or the history: whole-number parts split at a `.`
    /// (or `_`) followed by a digit. The words `latest`, `current` and `next` are not versions
    /// here (Flyway takes them, then can't read its own history row back).
    pub(crate) fn parse(text: &str) -> Result<MigrationVersion, String> {
        let normalized = text.replace('_', ".");
        let mut parts = Vec::new();
        let mut start = 0;
        let bytes = normalized.as_bytes();
        // Java's split on `\.(?=\d)`: at a dot followed by an ASCII digit. A dot at the very
        // start leaves an empty first part, which is no number.
        for (index, &byte) in bytes.iter().enumerate() {
            if byte == b'.' && bytes.get(index + 1).is_some_and(u8::is_ascii_digit) {
                parts.push(&normalized[start..index]);
                start = index + 1;
            }
        }
        parts.push(&normalized[start..]);
        let mut parsed = parts
            .into_iter()
            .map(Part::parse)
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| invalid_version(&normalized))?;
        while parsed.len() > 1 && parsed.last().is_some_and(Part::is_zero) {
            parsed.pop();
        }
        Ok(MigrationVersion {
            kind: Kind::Number,
            text: normalized,
            parts: parsed,
        })
    }

    /// The text as written (`_` read as `.`): what the history's `version` column holds.
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn is_latest(&self) -> bool {
        self.kind == Kind::Latest
    }

    pub(crate) fn is_current(&self) -> bool {
        self.kind == Kind::Current
    }

    pub(crate) fn is_next(&self) -> bool {
        self.kind == Kind::Next
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.kind == Kind::Empty
    }

    /// Flyway's `compareTo`, special versions included: the empty version is below everything,
    /// `latest` above everything, `current` below every number and `next` above every number.
    pub(crate) fn compare(&self, other: &MigrationVersion) -> Ordering {
        match (self.kind, other.kind) {
            (Kind::Empty, Kind::Empty) => Ordering::Equal,
            (Kind::Empty, _) => Ordering::Less,
            (Kind::Current, Kind::Current) => Ordering::Equal,
            (Kind::Current, _) => Ordering::Less,
            (Kind::Latest, Kind::Latest) => Ordering::Equal,
            (Kind::Latest, _) => Ordering::Greater,
            (_, Kind::Empty) | (_, Kind::Current) => Ordering::Greater,
            // As Flyway: anything against `next` is below it, `next` against itself too.
            (_, Kind::Next) | (_, Kind::Latest) => Ordering::Less,
            // `next` against a number: Flyway compares its number, -3, part by part.
            (Kind::Next, Kind::Number) | (Kind::Number, Kind::Number) => {
                let longest = self.parts.len().max(other.parts.len());
                let zero = Part::zero();
                (0..longest)
                    .map(|i| {
                        let a = self.parts.get(i).unwrap_or(&zero);
                        let b = other.parts.get(i).unwrap_or(&zero);
                        a.compare(b)
                    })
                    .find(|o| o.is_ne())
                    .unwrap_or(Ordering::Equal)
            }
        }
    }
}

impl fmt::Display for MigrationVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl PartialEq for MigrationVersion {
    /// Flyway's `equals`: the same special version, or `compareTo` gives 0.
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for MigrationVersion {}

impl PartialOrd for MigrationVersion {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for MigrationVersion {
    /// [`compare`](MigrationVersion::compare), except that `next` equals itself (Flyway's
    /// `compareTo` puts `next` below itself; its `equals` finds it the same object).
    fn cmp(&self, other: &Self) -> Ordering {
        if self.kind == Kind::Next && other.kind == Kind::Next {
            return Ordering::Equal;
        }
        self.compare(other)
    }
}

impl Hash for MigrationVersion {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.kind.hash(state);
        self.parts.hash(state);
    }
}

#[cfg(test)]
mod tests {
    //! Flyway 4.2.0's `MigrationVersionSmallTest`, case for case (13.10.3's `MigrationVersion`
    //! behaves the same for every one).
    use super::*;
    use std::collections::hash_map::DefaultHasher;

    fn v(text: &str) -> MigrationVersion {
        MigrationVersion::parse(text).unwrap()
    }

    fn hash(version: &MigrationVersion) -> u64 {
        let mut hasher = DefaultHasher::new();
        version.hash(&mut hasher);
        hasher.finish()
    }

    /// `MigrationVersionSmallTest.compareTo`
    #[test]
    fn compare_to() {
        let v1 = v("1");
        let v10 = v("1.0");
        let v11 = v("1.1");
        let v1100 = v("1.1.0.0");
        let v1101 = v("1.1.0.1");
        let v2 = v("2");
        let v201004171859 = v("201004171859");
        let v201004180000 = v("201004180000");
        let latest = MigrationVersion::latest();
        assert_eq!(v1.compare(&v10), Ordering::Equal);
        assert_eq!(v10.compare(&v1), Ordering::Equal);
        assert_eq!(v1.compare(&v11), Ordering::Less);
        assert_eq!(v11.compare(&v1), Ordering::Greater);
        assert_eq!(v11.compare(&v1100), Ordering::Equal);
        assert_eq!(v1100.compare(&v11), Ordering::Equal);
        assert_eq!(v11.compare(&v1101), Ordering::Less);
        assert_eq!(v1101.compare(&v11), Ordering::Greater);
        assert_eq!(v1101.compare(&v2), Ordering::Less);
        assert_eq!(v2.compare(&v1101), Ordering::Greater);
        assert_eq!(v201004171859.compare(&v201004180000), Ordering::Less);
        assert_eq!(v201004180000.compare(&v201004171859), Ordering::Greater);
        assert_eq!(v2.compare(&latest), Ordering::Less);
        assert_eq!(latest.compare(&v2), Ordering::Greater);
        assert_eq!(v201004180000.compare(&latest), Ordering::Less);
        assert_eq!(latest.compare(&v201004180000), Ordering::Greater);
    }

    /// `MigrationVersionSmallTest.testEquals`
    #[test]
    fn equal_versions_hash_alike() {
        let a1 = v("1.2.3.3");
        let a2 = v("1.2.3.3");
        assert_eq!(a1.compare(&a2), Ordering::Equal);
        assert_eq!(hash(&a1), hash(&a2));
    }

    /// `MigrationVersionSmallTest.testNumber`
    #[test]
    fn parts_compare_as_numbers() {
        assert_eq!(v("1.2.13.3").compare(&v("1.2.3.3")), Ordering::Greater);
    }

    /// `MigrationVersionSmallTest.testLength1`
    #[test]
    fn a_longer_version_is_greater() {
        assert_eq!(v("1.2.1.3").compare(&v("1.2.1")), Ordering::Greater);
    }

    /// `MigrationVersionSmallTest.testLength2`
    #[test]
    fn a_shorter_version_is_less() {
        assert_eq!(v("1.2.1").compare(&v("1.2.1.1")), Ordering::Less);
    }

    /// `MigrationVersionSmallTest.leadingZeroes`
    #[test]
    fn leading_zeroes() {
        let (v1, v2) = (v("1.0"), v("001.0"));
        assert_eq!(v1.compare(&v2), Ordering::Equal);
        assert_eq!(v1, v2);
        assert_eq!(hash(&v1), hash(&v2));
    }

    /// `MigrationVersionSmallTest.trailingZeroes`
    #[test]
    fn trailing_zeroes() {
        let (v1, v2) = (v("1.00"), v("1"));
        assert_eq!(v1.compare(&v2), Ordering::Equal);
        assert_eq!(v1, v2);
        assert_eq!(hash(&v1), hash(&v2));
    }

    /// `MigrationVersionSmallTest.fromVersionFactory`
    #[test]
    fn from_version_factory() {
        assert!(
            MigrationVersion::from_setting(&i64::MAX.to_string())
                .unwrap()
                .is_latest()
        );
        assert!(
            MigrationVersion::from_setting("latest")
                .unwrap()
                .is_latest()
        );
        assert!(
            MigrationVersion::from_setting("LATEST")
                .unwrap()
                .is_latest()
        );
        assert!(
            MigrationVersion::from_setting("current")
                .unwrap()
                .is_current()
        );
        assert!(MigrationVersion::from_setting("Next").unwrap().is_next());
        assert_eq!(v("1.2.3").text(), "1.2.3");
    }

    /// `MigrationVersionSmallTest.empty`
    #[test]
    fn empty() {
        let empty = MigrationVersion::empty();
        assert_eq!(empty, MigrationVersion::empty());
        assert_eq!(empty.compare(&MigrationVersion::empty()), Ordering::Equal);
        assert_eq!(empty.to_string(), "<< Empty Schema >>");
    }

    /// `MigrationVersionSmallTest.latest`
    #[test]
    fn latest() {
        let latest = MigrationVersion::latest();
        assert_eq!(latest, MigrationVersion::latest());
        assert_eq!(latest.compare(&MigrationVersion::latest()), Ordering::Equal);
    }

    /// `MigrationVersionSmallTest.zeros`
    #[test]
    fn zeros() {
        let (v1, v2) = (v("0.0"), v("0"));
        assert_eq!(v1.compare(&v2), Ordering::Equal);
        assert_eq!(v1, v2);
        assert_eq!(hash(&v1), hash(&v2));
    }

    /// `MigrationVersionSmallTest.missingNumber`, `.dot`, `.startDot`, `.endDot`, `.letters`,
    /// `.dash`, `.alphaNumeric`, with 13.10.3's message.
    #[test]
    fn what_is_not_a_version() {
        for (text, normalized) in [
            ("1..1", "1..1"),
            (".", "."),
            (".1", ".1"),
            ("1.", "1."),
            ("abc1.0", "abc1.0"),
            ("1.2.1-3", "1.2.1-3"),
            ("1.2.1a-3", "1.2.1a-3"),
            ("1_x", "1.x"),
            ("", ""),
            ("latest", "latest"),
        ] {
            assert_eq!(
                MigrationVersion::parse(text).unwrap_err(),
                format!("Version may only contain 0..9 and . (dot). Invalid version: {normalized}"),
                "{text}"
            );
        }
    }

    /// `MigrationVersionSmallTest.testWouldOverflowLong`
    #[test]
    fn parts_of_any_size() {
        let raw = "9999999999999999999999999999999999.8888888231231231231231298797298789132.22";
        assert_eq!(v(raw).text(), raw);
        assert_eq!(
            v("99999999999999999999").compare(&v("100000000000000000000")),
            Ordering::Less
        );
    }

    /// 13.10.3: `_` is read as `.`, and the text is kept as written (leading zeros too).
    #[test]
    fn underscores_and_leading_zeros_are_kept_in_the_text() {
        assert_eq!(v("9_4").text(), "9.4");
        assert_eq!(v("009_4").text(), "009.4");
        assert_eq!(v("0001").text(), "0001");
        assert_eq!(v("0001"), v("1"));
    }

    /// Java's `BigInteger` takes a sign: `-1` is a version below `0`, `+1` equals `1`.
    #[test]
    fn signs_as_big_integer_reads_them() {
        assert_eq!(v("-1").compare(&v("0")), Ordering::Less);
        assert_eq!(v("+1"), v("1"));
        assert_eq!(v("-0"), v("0"));
        assert_eq!(v("-2").compare(&v("-10")), Ordering::Greater);
        assert!(MigrationVersion::parse("+").is_err());
        assert!(MigrationVersion::parse("1.-2").is_err());
    }

    /// `current` is below every number, `next` above every number, as in Flyway's `compareTo`.
    #[test]
    fn current_and_next_against_numbers() {
        let current = MigrationVersion::from_setting("current").unwrap();
        let next = MigrationVersion::from_setting("next").unwrap();
        assert_eq!(current.compare(&v("0")), Ordering::Less);
        assert_eq!(v("0").compare(&current), Ordering::Greater);
        assert_eq!(v("999").compare(&next), Ordering::Less);
        assert_eq!(next.compare(&v("0")), Ordering::Less);
        assert_eq!(next.compare(&v("-5")), Ordering::Greater);
        assert_eq!(next.compare(&next), Ordering::Less);
        assert_eq!(next, MigrationVersion::from_setting("next").unwrap());
        assert_eq!(MigrationVersion::empty().compare(&current), Ordering::Less);
    }
}
