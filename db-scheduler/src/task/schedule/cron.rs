//! Cron schedules: Java's `CronSchedule` and `CronStyle`.
//!
//! Java db-scheduler reads cron patterns with the cron-utils library. This port finds the times
//! with the `croner` crate, and reads the patterns itself, the way cron-utils reads them: which
//! fields each style has, which values and special characters each field takes, how the days of
//! the week are numbered and named, what a step or a range covers, and how `a || b` and `a|b`
//! patterns split. It then hands croner each field as a plain list of values, plus the special
//! days croner knows (`L`, `W`, `LW`, `#`, `nL`). croner does the rest: whether a day must match
//! the day of month *and* the day of week or either one, time zones, and the search.
//!
//! Where the two still differ, the difference is measured, not guessed: `tests/cron_oracle.rs`
//! runs about 130,000 answers Java's cron-utils gave (`tests/cron_cases/`) through this code,
//! and every case that comes out differently must fall under one of the reasons written down in
//! `docs/PORTING.md` ("Cron"). In short: where Java quietly reads only part of a malformed or
//! contradictory pattern, it is refused here with the reason; on the days the clocks change, a
//! time in the hour that is skipped runs when the clocks reach the new time, and a time in the
//! hour that repeats follows croner's rules; `15W` on a month-end Sunday is the Friday before;
//! and a run that ended part-way through a second does not carry the fraction into the next
//! time.

use std::collections::BTreeSet;
use std::fmt;
use std::hash::{Hash, Hasher};

use chrono::{DateTime, Datelike, NaiveDate, TimeDelta, TimeZone, Utc};
use croner::Cron;
use croner::parser::{CronParser, Seconds, Year};

use super::{NEVER, Schedule};
use crate::task::ExecutionComplete;
use crate::zone::RulesFn;
use crate::{Error, Instant, ZoneId, java_fmt};

/// Which cron dialect a pattern is written in: Java's `CronStyle`.
///
/// The styles differ in how many fields there are and what the first one means. SPRING53, the
/// default, puts seconds first, so `0 0 12 * * ?` is noon every day.
///
/// | style | fields | day of week | special characters |
/// | --- | --- | --- | --- |
/// | `SPRING53` | sec min hour dom month dow | 0-7, 0 and 7 (`SUN`) are Sunday | `?`, `L`, `L-n`, `W`, `LW`, `#`, `nL`, `@daily` and the other nicknames |
/// | `SPRING` | sec min hour dom month dow | 0-7, 0 and 7 (`SUN`) are Sunday | `?`, `#` |
/// | `QUARTZ` | sec min hour dom month dow \[year\] | 1-7, 1 (`SUN`) is Sunday | `?`, `L`, `L-n`, `W`, `LW`, `#`, `nL`; one of dom and dow must be `?` |
/// | `UNIX` | min hour dom month dow | 0-7, 0 and 7 (`SUN`) are Sunday | none; a day matches dom *or* dow |
/// | `CRON4J` | min hour dom month dow | 0-6, 0 (`SUN`) is Sunday | `L` in dom; a day matches dom *and* dow |
///
/// Everywhere a list (`1,15`), a range (`MON-FRI`), a step (`*/15`, `5/15`, `1-30/2`) or `*`
/// may stand for a value, and several patterns may be joined, as `a || b`, or field by field, as
/// `0 0 12|18 * * ?` (noon and six). A range of days of the week may wrap past the end of the
/// week (`FRI-MON`), except in UNIX and CRON4J; no other range may.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "UPPERCASE")]
pub enum CronStyle {
    Cron4j,
    Quartz,
    Unix,
    Spring,
    #[default]
    Spring53,
}

impl CronStyle {
    /// Java's name: `CRON4J`, `QUARTZ`, `UNIX`, `SPRING`, `SPRING53`.
    pub fn name(self) -> &'static str {
        match self {
            CronStyle::Cron4j => "CRON4J",
            CronStyle::Quartz => "QUARTZ",
            CronStyle::Unix => "UNIX",
            CronStyle::Spring => "SPRING",
            CronStyle::Spring53 => "SPRING53",
        }
    }
}

impl fmt::Display for CronStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A cron pattern, read in a zone: Java's `CronSchedule`. The pattern `-` means disabled.
///
/// The pattern is checked when the schedule is made, so a wrong one fails where the task that
/// owns it is still named. A pattern that never matches again (the 29th of February that is
/// also the first Monday) is not an error: its next time is [`NEVER`], as in Java.
#[derive(Clone)]
pub struct CronSchedule {
    pattern: String,
    zone: ZoneId,
    cron_style: CronStyle,
    /// The pattern in croner's terms: one part, or one per pattern of an `a || b` or `a|b`
    /// pattern. Empty when disabled.
    parts: Vec<Part>,
}

#[derive(Clone)]
struct Part {
    cron: Cron,
    /// `L-n` in the day of month, which croner does not have: croner is given the days it can
    /// fall on (28-n to 31-n), and only the one n days before the month's last day is kept.
    days_before_last: Option<u32>,
}

impl CronSchedule {
    const DISABLED: &'static str = "-";

    /// In the machine's zone, in the default style (`SPRING53`): Java's `new CronSchedule(pattern)`.
    pub fn new(pattern: &str) -> Result<CronSchedule, Error> {
        Self::with_style(pattern, ZoneId::system_default(), CronStyle::default())
    }

    /// In `zone`, in the default style (`SPRING53`).
    pub fn with_zone(pattern: &str, zone: ZoneId) -> Result<CronSchedule, Error> {
        Self::with_style(pattern, zone, CronStyle::default())
    }

    pub fn with_style(
        pattern: &str,
        zone: ZoneId,
        cron_style: CronStyle,
    ) -> Result<CronSchedule, Error> {
        let parts = if pattern == Self::DISABLED {
            vec![]
        } else {
            compile(pattern, cron_style)?
        };
        Ok(CronSchedule {
            pattern: pattern.to_owned(),
            zone,
            cron_style,
            parts,
        })
    }

    pub fn pattern(&self) -> &str {
        &self.pattern
    }

    pub fn zone(&self) -> &ZoneId {
        &self.zone
    }

    pub fn cron_style(&self) -> CronStyle {
        self.cron_style
    }
}

impl Schedule for CronSchedule {
    /// The first time after the run ended that matches, read in the schedule's own zone, so
    /// that `0 05 13,20 * * ?` in New York means five past one in New York. For a pattern of
    /// several patterns, the earliest of their next times.
    fn next_execution_time(
        &self,
        execution_complete: &ExecutionComplete,
    ) -> Result<Instant, Error> {
        if self.is_disabled() {
            return Err(Error::UnsupportedOperation(
                "Schedule is marked as disabled. Method should never be called".to_owned(),
            ));
        }
        let after = execution_complete.time_done();
        let next = self
            .parts
            .iter()
            .filter_map(|part| self.zone.with_rules(NextAfter { part, after }))
            .min();
        match next {
            Some(next) => Ok(next),
            None => {
                tracing::error!(
                    "Cron-pattern did not return any further execution-times. This behavior is \
                     currently not supported by the scheduler. Setting next execution-time to \
                     far-future, aka \"NEVER\" ({})",
                    java_fmt::instant(*NEVER)
                );
                Ok(*NEVER)
            }
        }
    }

    fn is_deterministic(&self) -> bool {
        true
    }

    fn is_disabled(&self) -> bool {
        self.pattern == Self::DISABLED
    }
}

struct NextAfter<'a> {
    part: &'a Part,
    after: Instant,
}

impl RulesFn<Option<Instant>> for NextAfter<'_> {
    fn call<Tz: TimeZone>(self, zone: &Tz) -> Option<Instant>
    where
        Tz::Offset: Copy,
    {
        let start = self.after.with_timezone(zone);
        // As cron-utils: a time more than 100 years ahead is no time.
        let last_year = start.year() + 100;
        let mut next = self.part.cron.find_next_occurrence(&start, false).ok()?;
        loop {
            if next.year() > last_year {
                return None;
            }
            let Some(days_before_last) = self.part.days_before_last else {
                break;
            };
            let date = next.date_naive();
            if date.day() + days_before_last == days_in_month(date) {
                break;
            }
            // One of the other days `L-n` can fall on: on to the next day.
            let from = first_instant_of(zone, date.succ_opt()?)?;
            next = self.part.cron.find_next_occurrence(&from, true).ok()?;
        }
        Some(next.with_timezone(&Utc))
    }
}

fn days_in_month(date: NaiveDate) -> u32 {
    let first_of_next = if date.month() == 12 {
        NaiveDate::from_ymd_opt(date.year() + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(date.year(), date.month() + 1, 1)
    };
    first_of_next
        .and_then(|d| d.pred_opt())
        .map_or(31, |d| d.day())
}

/// The first instant of `date` in `zone`: midnight, or, when the clocks skipped midnight, the
/// first minute of the day that happened.
fn first_instant_of<Tz: TimeZone>(zone: &Tz, date: NaiveDate) -> Option<DateTime<Tz>> {
    let midnight = date.and_hms_opt(0, 0, 0)?;
    (0..=24 * 60).find_map(|minute| {
        zone.from_local_datetime(&(midnight + TimeDelta::minutes(minute)))
            .earliest()
    })
}

impl PartialEq for CronSchedule {
    fn eq(&self, other: &Self) -> bool {
        self.cron_style == other.cron_style
            && self.zone == other.zone
            && self.pattern == other.pattern
    }
}

impl Eq for CronSchedule {}

impl Hash for CronSchedule {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.cron_style.hash(state);
        self.zone.hash(state);
        self.pattern.hash(state);
    }
}

impl fmt::Display for CronSchedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "CronSchedule pattern={}, cronStyle={}, zone={}",
            self.pattern, self.cron_style, self.zone
        )
    }
}

impl fmt::Debug for CronSchedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

// --- reading a pattern -----------------------------------------------------------------------

/// Reads `pattern` in `style`, or says why it can't.
fn compile(pattern: &str, style: CronStyle) -> Result<Vec<Part>, Error> {
    let invalid = |why: String| {
        Error::illegal_argument(format!("Invalid {style} cron pattern '{pattern}': {why}"))
    };
    let mut parts = vec![];
    for single in split(pattern).map_err(invalid)? {
        let (text, days_before_last) = croner_text(&single, style).map_err(invalid)?;
        let cron = croner_parser(style)
            .parse(&text)
            .map_err(|e| invalid(e.to_string()))?;
        parts.push(Part {
            cron,
            days_before_last,
        });
    }
    Ok(parts)
}

fn croner_parser(style: CronStyle) -> CronParser {
    let (seconds, year, quartz_weekdays, day_of_month_and_day_of_week) = match style {
        CronStyle::Quartz => (Seconds::Required, Year::Required, true, true),
        CronStyle::Spring | CronStyle::Spring53 => {
            (Seconds::Required, Year::Disallowed, false, true)
        }
        CronStyle::Unix => (Seconds::Disallowed, Year::Disallowed, false, false),
        CronStyle::Cron4j => (Seconds::Disallowed, Year::Disallowed, false, true),
    };
    CronParser::builder()
        .seconds(seconds)
        .year(year)
        .alternative_weekdays(quartz_weekdays)
        .dom_and_dow(day_of_month_and_day_of_week)
        .build()
}

/// The patterns `expression` is made of, as cron-utils splits them: `a || b` is `a` and `b`;
/// `0 0 12|18 ? * MON|FRI` is `0 0 12 ? * MON` and `0 0 18 ? * FRI`, alternatives taken field by
/// field, in order.
fn split(expression: &str) -> Result<Vec<String>, String> {
    let out = if expression.starts_with('@') && nickname(expression).is_some() {
        vec![expression.to_owned()]
    } else if expression.contains("||") {
        let mut out = vec![];
        for piece in java_split(expression, "||") {
            out.extend(split(piece)?);
        }
        out
    } else if expression.contains('|') {
        let words = java_split_whitespace(expression);
        let count = words
            .iter()
            .map(|word| java_split(word, "|").len())
            .max()
            .unwrap_or(0);
        let mut out = vec![];
        for alternative in 0..count {
            let mut fields = vec![];
            for &word in &words {
                if word.contains('|') {
                    let pieces = java_split(word, "|");
                    let piece = pieces.get(alternative).ok_or_else(|| {
                        format!("'{word}' has fewer alternatives than another field")
                    })?;
                    fields.push(*piece);
                } else {
                    fields.push(word);
                }
            }
            out.extend(split(fields.join(" ").trim())?);
        }
        out
    } else {
        vec![expression.to_owned()]
    };
    if out.is_empty() {
        return Err("the pattern is empty".into());
    }
    Ok(out)
}

/// Java's `String.split`: without a match, the text itself; otherwise the pieces, less the
/// empty ones at the end.
fn java_split<'a>(text: &'a str, separator: &str) -> Vec<&'a str> {
    if !text.contains(separator) {
        return vec![text];
    }
    let mut pieces: Vec<&str> = text.split(separator).collect();
    while pieces.last() == Some(&"") {
        pieces.pop();
    }
    pieces
}

/// Java's `\s`: the characters cron-utils separates fields with.
fn is_java_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r')
}

/// Java's `text.split("\\s+")`.
fn java_split_whitespace(text: &str) -> Vec<&str> {
    if !text.contains(is_java_space) {
        return vec![text];
    }
    let mut pieces: Vec<&str> = text
        .split(is_java_space)
        .enumerate()
        .filter(|(i, piece)| *i == 0 || !piece.is_empty())
        .map(|(_, piece)| piece)
        .collect();
    while pieces.last() == Some(&"") {
        pieces.pop();
    }
    pieces
}

/// SPRING53's nicknames, matched on the pattern as written (as cron-utils does).
fn nickname(pattern: &str) -> Option<&'static str> {
    match pattern {
        "@yearly" | "@annually" => Some("0 0 0 1 1 *"),
        "@monthly" => Some("0 0 0 1 * *"),
        "@weekly" => Some("0 0 0 * * 0"),
        "@daily" | "@midnight" => Some("0 0 0 * * *"),
        "@hourly" => Some("0 0 * * * *"),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field {
    Second,
    Minute,
    Hour,
    DayOfMonth,
    Month,
    DayOfWeek,
    Year,
}

impl fmt::Display for Field {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Field::Second => "the seconds",
            Field::Minute => "the minutes",
            Field::Hour => "the hours",
            Field::DayOfMonth => "the day of month",
            Field::Month => "the month",
            Field::DayOfWeek => "the day of week",
            Field::Year => "the year",
        })
    }
}

const FIVE_FIELDS: [Field; 5] = [
    Field::Minute,
    Field::Hour,
    Field::DayOfMonth,
    Field::Month,
    Field::DayOfWeek,
];
const SIX_FIELDS: [Field; 6] = [
    Field::Second,
    Field::Minute,
    Field::Hour,
    Field::DayOfMonth,
    Field::Month,
    Field::DayOfWeek,
];
const SEVEN_FIELDS: [Field; 7] = [
    Field::Second,
    Field::Minute,
    Field::Hour,
    Field::DayOfMonth,
    Field::Month,
    Field::DayOfWeek,
    Field::Year,
];

const MONTHS: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];
const DAYS: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];

/// The lowest and highest value of a field, in a style. CRON4J's day of month starts at 0, a
/// day that never comes: `*/10` there is the 10th, 20th and 30th.
fn bounds(field: Field, style: CronStyle) -> (u32, u32) {
    match field {
        Field::Second | Field::Minute => (0, 59),
        Field::Hour => (0, 23),
        Field::DayOfMonth if style == CronStyle::Cron4j => (0, 31),
        Field::DayOfMonth => (1, 31),
        Field::Month => (1, 12),
        Field::DayOfWeek => match style {
            CronStyle::Quartz => (1, 7),
            CronStyle::Cron4j => (0, 6),
            _ => (0, 7),
        },
        Field::Year => (1970, 2099),
    }
}

/// The largest step a field takes, as cron-utils: its highest value, or for the year the
/// number of years.
fn max_step(field: Field, style: CronStyle) -> u32 {
    let (low, high) = bounds(field, style);
    if field == Field::Year {
        high - low + 1
    } else {
        high
    }
}

/// The styles that number the days of the week 0-7, with 0 and 7 both Sunday.
fn sunday_is_zero_and_seven(field: Field, style: CronStyle) -> bool {
    field == Field::DayOfWeek
        && matches!(
            style,
            CronStyle::Spring | CronStyle::Spring53 | CronStyle::Unix
        )
}

fn supports_question_mark(style: CronStyle) -> bool {
    matches!(
        style,
        CronStyle::Quartz | CronStyle::Spring | CronStyle::Spring53
    )
}

fn supports_l_in_day_of_month(style: CronStyle) -> bool {
    matches!(
        style,
        CronStyle::Quartz | CronStyle::Spring53 | CronStyle::Cron4j
    )
}

fn supports_days_before_last(style: CronStyle) -> bool {
    matches!(style, CronStyle::Quartz | CronStyle::Spring53)
}

fn supports_w(style: CronStyle) -> bool {
    matches!(style, CronStyle::Quartz | CronStyle::Spring53)
}

fn supports_hash(style: CronStyle) -> bool {
    matches!(
        style,
        CronStyle::Quartz | CronStyle::Spring | CronStyle::Spring53
    )
}

fn supports_l_in_day_of_week(style: CronStyle) -> bool {
    matches!(style, CronStyle::Quartz | CronStyle::Spring53)
}

/// One pattern (no `||` or `|`) as croner should read it, with the `L-n` croner cannot read; or
/// why it can't be read.
fn croner_text(pattern: &str, style: CronStyle) -> Result<(String, Option<u32>), String> {
    let pattern = if pattern.starts_with('@') {
        match nickname(pattern) {
            Some(_) if style != CronStyle::Spring53 => {
                return Err(
                    "nicknames such as @daily are only supported in SPRING53 patterns".into(),
                );
            }
            Some(expanded) => expanded,
            None => return Err(format!("{pattern} is not a nickname this style knows")),
        }
    } else {
        pattern
    };
    if !pattern.is_ascii() {
        return Err("only ASCII characters are allowed".into());
    }
    // As cron-utils: runs of whitespace separate the fields, and case does not matter.
    let upper = pattern.to_ascii_uppercase();
    let mut fields: Vec<&str> = upper
        .split(is_java_space)
        .filter(|field| !field.is_empty())
        .collect();
    if fields.is_empty() {
        return Err("the pattern is empty".into());
    }
    let kinds: &[Field] = match (style, fields.len()) {
        (CronStyle::Unix | CronStyle::Cron4j, 5) => &FIVE_FIELDS,
        (CronStyle::Spring | CronStyle::Spring53, 6) => &SIX_FIELDS,
        (CronStyle::Quartz, 6 | 7) => &SEVEN_FIELDS,
        (_, count) => {
            let expected = match style {
                CronStyle::Unix | CronStyle::Cron4j => "5",
                CronStyle::Spring | CronStyle::Spring53 => "6",
                CronStyle::Quartz => "6 or 7",
            };
            return Err(format!(
                "it has {count} fields; {style} patterns have {expected}"
            ));
        }
    };
    if let Some(field) = fields.iter().find(|field| field.ends_with(',')) {
        return Err(format!("trailing commas are not permitted: '{field}'"));
    }
    let (day_of_month, day_of_week) = match kinds.len() {
        5 => (fields[2], fields[4]),
        _ => (fields[3], fields[5]),
    };
    match style {
        // cron-utils' rule for QUARTZ: exactly one of the two day fields is '?'.
        CronStyle::Quartz if (day_of_month == "?") == (day_of_week == "?") => {
            return Err(
                "exactly one of the day of month and the day of week must be '?' (both, a \
                 day-of-week AND a day-of-month parameter, are not supported)"
                    .into(),
            );
        }
        // cron-utils accepts both, and the pattern then never runs.
        CronStyle::Spring | CronStyle::Spring53 if day_of_month == "?" && day_of_week == "?" => {
            return Err(
                "the day of month and the day of week cannot both be '?': give one of them '*'"
                    .into(),
            );
        }
        _ => {}
    }
    if style == CronStyle::Quartz && fields.len() == 6 {
        fields.push("*"); // no year: every year cron-utils knows, 1970 to 2099
    }
    let mut out = Vec::with_capacity(fields.len());
    let mut days_before_last = None;
    for (text, field) in fields.iter().zip(kinds) {
        let (croner, before_last) = field_text(text, *field, style)?;
        out.push(croner);
        days_before_last = days_before_last.or(before_last);
    }
    Ok((out.join(" "), days_before_last))
}

/// One field, as croner should read it.
fn field_text(text: &str, field: Field, style: CronStyle) -> Result<(String, Option<u32>), String> {
    let day_field = matches!(field, Field::DayOfMonth | Field::DayOfWeek);
    // `*` and `*/1` are any value, and leave a day field to the other one to decide.
    if (text == "*" || text == "*/1") && field != Field::Year {
        return Ok(("*".into(), None));
    }
    if text == "?" {
        return if day_field && supports_question_mark(style) {
            Ok(("?".into(), None))
        } else {
            Err(format!("'?' is not allowed in {field} of {style} patterns"))
        };
    }
    let items: Vec<&str> = text.split(',').collect();
    let in_list = items.len() > 1;
    let mut values = BTreeSet::new();
    let mut specials = vec![];
    let mut days_before_last = None;
    for item in items {
        if item.is_empty() {
            return Err(format!("{field} has an empty item: '{text}'"));
        }
        match special(item, field, style, in_list)? {
            Some(Special::Croner(text)) => specials.push(text),
            Some(Special::DaysBeforeLast(n)) => days_before_last = Some(n),
            Some(Special::Value(value)) => {
                values.insert(value);
            }
            None => values.extend(plain_values(item, field, style)?),
        }
    }
    if let Some(n) = days_before_last {
        values.extend((28 - n.min(27)..=31 - n).filter(|day| *day >= 1));
    }
    if field == Field::DayOfMonth && style == CronStyle::Cron4j {
        values.remove(&0);
        if values.is_empty() && specials.is_empty() {
            return Err(format!("'{text}': there is no day 0, so it never runs"));
        }
    }
    let values: BTreeSet<u32> = values
        .into_iter()
        .map(|value| croner_day_of_week(value, field, style))
        .collect();
    let mut out: Vec<String> = values.iter().map(u32::to_string).collect();
    out.extend(specials);
    Ok((out.join(","), days_before_last))
}

/// croner reads Sunday as 0 (and QUARTZ's 1); 7 is Sunday too in the 0-7 styles.
fn croner_day_of_week(value: u32, field: Field, style: CronStyle) -> u32 {
    if sunday_is_zero_and_seven(field, style) && value == 7 {
        0
    } else {
        value
    }
}

enum Special {
    /// Handed to croner as written.
    Croner(String),
    /// `L-n` in the day of month.
    DaysBeforeLast(u32),
    /// A special that stands for a plain value.
    Value(u32),
}

/// The special characters: `?`, `L`, `L-n`, `W`, `LW`, `#`, `nL`. None for a plain item.
fn special(
    item: &str,
    field: Field,
    style: CronStyle,
    in_list: bool,
) -> Result<Option<Special>, String> {
    if item == "?" {
        return Err(format!("'?' cannot be part of a list in {field}"));
    }
    if item.contains('?') {
        return Err(format!("'{item}' is not a value of {field}"));
    }
    let not_allowed =
        |what: &str| format!("'{what}' is not allowed in {field} of {style} patterns");
    let alone = |what: &str| {
        format!(
            "'{what}' cannot be part of a list in {field} (Java db-scheduler would ignore it \
             there): give it its own task"
        )
    };
    match field {
        Field::DayOfMonth => {
            let (_, high) = bounds(field, style);
            if item == "L" || item == "LW" || item.starts_with("L-") || item.ends_with('W') {
                let allowed = match item {
                    "L" => supports_l_in_day_of_month(style),
                    i if i.starts_with("L-") => supports_days_before_last(style),
                    _ => supports_w(style),
                };
                if !allowed {
                    return Err(not_allowed(item));
                }
                if in_list {
                    return Err(alone(item));
                }
            }
            if item == "L" || item == "LW" {
                return Ok(Some(Special::Croner(item.into())));
            }
            if let Some(n) = item.strip_prefix("L-") {
                return match number(n) {
                    Some(n @ 1..=30) => Ok(Some(Special::DaysBeforeLast(n))),
                    Some(31) => Err(format!("'{item}': no month has 32 days, so it never runs")),
                    _ => Err(format!(
                        "'{item}' is not a value of {field}: n in L-n is 1 to 30"
                    )),
                };
            }
            if let Some(day) = item.strip_suffix('W') {
                return match number(day) {
                    Some(day @ 1..=31) => Ok(Some(Special::Croner(format!("{day}W")))),
                    Some(day) => Err(format!(
                        "'{item}': {day} is out of range for {field} (1-{high})"
                    )),
                    None => Err(format!("'{item}' is not a value of {field}")),
                };
            }
            if item.ends_with('L') {
                return Err(format!(
                    "'{item}' is not supported in {field}: write 'L' for the last day of the month"
                ));
            }
        }
        Field::DayOfWeek => {
            if item == "L" {
                // As cron-utils: the last day of the week, 7 - Saturday in QUARTZ, Sunday in
                // SPRING53.
                return if supports_l_in_day_of_week(style) {
                    Ok(Some(Special::Value(7)))
                } else {
                    Err(not_allowed("L"))
                };
            }
            if item.starts_with("L-") {
                return Err(format!("'{item}' is not supported in {field}"));
            }
            if let Some((day, nth)) = item.split_once('#') {
                if !supports_hash(style) {
                    return Err(not_allowed("#"));
                }
                let day = value(day, field, style)?;
                let nth = number(nth)
                    .filter(|n| (1..=5).contains(n))
                    .ok_or_else(|| format!("'{item}': the number after '#' must be 1 to 5"))?;
                let day = croner_day_of_week(day, field, style);
                return Ok(Some(Special::Croner(format!("{day}#{nth}"))));
            }
            if let Some(day) = item.strip_suffix('L') {
                if !supports_l_in_day_of_week(style) {
                    return Err(not_allowed("L"));
                }
                if in_list && number(day).is_none() {
                    // cron-utils refuses FRIL in a list (alone it is the last Friday); 6L is fine
                    return Err(format!(
                        "'{item}' cannot be part of a list in {field}: write the day as a number, \
                         as in '{}L'",
                        value(day, field, style).unwrap_or(5)
                    ));
                }
                let day = croner_day_of_week(value(day, field, style)?, field, style);
                return Ok(Some(Special::Croner(format!("{day}L"))));
            }
        }
        _ => {}
    }
    Ok(None)
}

/// The values a plain item stands for: a value, a range, a step, or `*` in a list.
fn plain_values(item: &str, field: Field, style: CronStyle) -> Result<Vec<u32>, String> {
    let (low, high) = bounds(field, style);
    // FRI-MON: Friday to Monday, past the end of the week (but not in UNIX or CRON4J).
    let week_wraps = field == Field::DayOfWeek
        && matches!(
            style,
            CronStyle::Quartz | CronStyle::Spring | CronStyle::Spring53
        );
    if item == "*" {
        return Ok((low..=high).collect());
    }
    if let Some((start, step)) = item.split_once('/') {
        let step_value =
            number(step).ok_or_else(|| format!("'{item}': the step after '/' must be a number"))?;
        if step_value == 0 {
            return Err(format!("'{item}': the step must be at least 1"));
        }
        let largest = max_step(field, style);
        if step_value > largest {
            return Err(format!(
                "'{item}': the step must be at most {largest} in {field}"
            ));
        }
        let (from, to) = match start {
            "*" | "" => (low, high),
            start => match start.split_once('-') {
                Some((from, to)) => {
                    let (from, to) = (value(from, field, style)?, value(to, field, style)?);
                    if from > to {
                        return Err(format!(
                            "'{item}': a range with a step must go from low to high"
                        ));
                    }
                    if sunday_is_zero_and_seven(field, style) && step_value == 7 {
                        // cron-utils refuses these ("Period 0 not in range")
                        return Err(format!(
                            "'{item}': a range of days of the week cannot step by 7"
                        ));
                    }
                    (from, to)
                }
                None => {
                    let from = value(start, field, style)?;
                    // As cron-utils: 7/2 is 0/2, Sunday, Tuesday, Thursday and Saturday.
                    let from = if sunday_is_zero_and_seven(field, style) && from == 7 {
                        0
                    } else {
                        from
                    };
                    (from, high)
                }
            },
        };
        return Ok((from..=to).step_by(step_value as usize).collect());
    }
    if let Some((from, to)) = item.split_once('-') {
        let (from, to) = (value(from, field, style)?, value(to, field, style)?);
        if from <= to {
            return Ok((from..=to).collect());
        }
        if week_wraps {
            return Ok((from..=high).chain(low..=to).collect());
        }
        return Err(format!("'{item}': a range must go from low to high"));
    }
    Ok(vec![value(item, field, style)?])
}

/// A plain number: ASCII digits only, leading zeros allowed.
fn number(text: &str) -> Option<u32> {
    if text.is_empty() || text.len() > 9 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// A value of a field, by number or (months, days of the week) by name, in range. `SUN` is 7
/// in the styles that number the days 0-7 (so `MON-SUN` is the whole week), 0 in CRON4J and 1
/// in QUARTZ - as cron-utils reads it.
fn value(text: &str, field: Field, style: CronStyle) -> Result<u32, String> {
    let (low, high) = bounds(field, style);
    let by_name = match field {
        Field::Month => MONTHS.iter().position(|m| *m == text).map(|i| i as u32 + 1),
        Field::DayOfWeek => DAYS.iter().position(|d| *d == text).map(|i| match style {
            CronStyle::Quartz => i as u32 + 1,
            CronStyle::Cron4j => i as u32,
            _ if i == 0 => 7,
            _ => i as u32,
        }),
        _ => None,
    };
    let found = by_name
        .or_else(|| number(text))
        .ok_or_else(|| format!("'{text}' is not a value of {field}"))?;
    if !(low..=high).contains(&found) {
        return Err(format!(
            "{found} is out of range for {field} ({low}-{high})"
        ));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use chrono::{DateTime, Months};

    use super::*;

    fn at(text: &str) -> Instant {
        DateTime::parse_from_rfc3339(text)
            .unwrap()
            .with_timezone(&Utc)
    }

    fn zone(id: &str) -> ZoneId {
        ZoneId::of(id).unwrap()
    }

    fn next_of(schedule: &CronSchedule, done: Instant) -> Instant {
        schedule
            .next_execution_time(&ExecutionComplete::simulated_success(done))
            .unwrap()
    }

    fn next(pattern: &str, style: CronStyle, zone_id: &str, done: &str) -> String {
        let schedule = CronSchedule::with_style(pattern, zone(zone_id), style).unwrap();
        java_fmt::instant(next_of(&schedule, at(done)))
    }

    /// The first `count` times after `done`.
    fn times(
        pattern: &str,
        style: CronStyle,
        zone_id: &str,
        done: &str,
        count: usize,
    ) -> Vec<String> {
        let schedule = CronSchedule::with_style(pattern, zone(zone_id), style).unwrap();
        let mut t = at(done);
        (0..count)
            .map(|_| {
                t = next_of(&schedule, t);
                java_fmt::instant(t)
            })
            .collect()
    }

    fn refusal(pattern: &str, style: CronStyle) -> String {
        CronSchedule::with_style(pattern, ZoneId::utc(), style)
            .unwrap_err()
            .to_string()
    }

    fn text(pattern: &str, style: CronStyle) -> String {
        croner_text(pattern, style).unwrap().0
    }

    // Java's CronTest, test for test.

    #[test]
    fn should_validate_pattern() {
        let error = CronSchedule::new("asdf asdf asdf").unwrap_err();
        assert!(matches!(error, Error::IllegalArgument(_)));
    }

    fn assert_next(done: Instant, schedule: CronSchedule, expected: Instant) {
        assert_eq!(next_of(&schedule, done), expected, "{schedule}");
    }

    #[test]
    fn should_generate_next_date_correctly() {
        let system = ZoneId::system_default();
        let done = system.resolve(
            chrono::NaiveDate::from_ymd_opt(2000, 1, 1)
                .unwrap()
                .and_hms_opt(12, 0, 0)
                .unwrap(),
        );
        let local = system.local_date_time(done);
        let in_system = |l: chrono::NaiveDateTime| system.resolve(l);
        let cron = |p: &str| CronSchedule::new(p).unwrap();
        assert_next(done, cron("0 * * * * ?"), done + TimeDelta::minutes(1));
        assert_next(done, cron("0 0 * * * ?"), done + TimeDelta::hours(1));
        assert_next(
            done,
            cron("0 0 12 * * ?"),
            in_system(local + chrono::Days::new(1)),
        );
        assert_next(
            done,
            cron("0 0 12 1 * ?"),
            in_system(local + Months::new(1)),
        );
        assert_next(
            done,
            cron("0 0 12 1 1 ?"),
            in_system(local + Months::new(12)),
        );
    }

    #[test]
    fn should_generate_next_date_correctly_with_quartz_cron() {
        let utc = ZoneId::utc();
        let done = at("2000-01-01T12:00:00Z");
        let quartz = |p: &str| CronSchedule::with_style(p, utc.clone(), CronStyle::Quartz).unwrap();
        assert_next(done, quartz("0 * * * * ? *"), at("2000-01-01T12:01:00Z"));
        assert_next(done, quartz("0 0 * * * ? *"), at("2000-01-01T13:00:00Z"));
        assert_next(done, quartz("0 0 12 * * ? *"), at("2000-01-02T12:00:00Z"));
        assert_next(done, quartz("0 0 12 1 * ? *"), at("2000-02-01T12:00:00Z"));
        assert_next(
            done,
            quartz("0 0 12 1 1 ? 2005"),
            at("2005-01-01T12:00:00Z"),
        );
    }

    #[test]
    fn should_generate_next_date_correctly_with_unix_cron() {
        let utc = ZoneId::utc();
        let done = at("2000-01-01T12:00:00Z");
        let unix = |p: &str| CronSchedule::with_style(p, utc.clone(), CronStyle::Unix).unwrap();
        assert_next(done, unix("* * * * *"), at("2000-01-01T12:01:00Z"));
        assert_next(done, unix("0 * * * *"), at("2000-01-01T13:00:00Z"));
        assert_next(done, unix("0 12 * * *"), at("2000-01-02T12:00:00Z"));
        assert_next(done, unix("0 12 1 * *"), at("2000-02-01T12:00:00Z"));
        assert_next(done, unix("0 12 1 1 *"), at("2001-01-01T12:00:00Z"));
    }

    #[test]
    fn should_take_time_zone_into_account() {
        // British Summer Time 2019 ends at 2am on Sunday 27th October: midday on the 27th is
        // 25 hours after midday on the 26th.
        let london = zone("Europe/London");
        let done = at("2019-10-26T12:00:00+01:00");
        let schedule = CronSchedule::with_zone("0 0 12 * * ?", london).unwrap();
        assert_next(done, schedule, done + TimeDelta::hours(25));
    }

    #[test]
    fn should_always_use_time_zone() {
        // 11am UTC = 12pm BST
        let done = at("2019-10-26T11:00:00Z");
        let london = CronSchedule::with_zone("0 0 12 * * ?", zone("Europe/London")).unwrap();
        assert_next(done, london, done + TimeDelta::hours(25));
        // Every day at 13:05 and 20:05 New York time; midday UTC is 07:00 there.
        let new_york =
            CronSchedule::with_zone("0 05 13,20 * * ?", zone("America/New_York")).unwrap();
        assert_next(
            at("2000-01-01T12:00:00Z"),
            new_york,
            at("2000-01-01T13:05:00-05:00"),
        );
    }

    #[test]
    fn should_mark_schedule_as_disabled() {
        assert!(CronSchedule::new("-").unwrap().is_disabled());
        assert!(!CronSchedule::new("0 * * * * ?").unwrap().is_disabled());
    }

    #[test]
    fn should_not_fail_on_cronschedule_without_next_execution_time() {
        let schedule = CronSchedule::with_style(
            "0 0 0 29 2 MON#1",
            ZoneId::system_default(),
            CronStyle::Spring53,
        )
        .unwrap();
        assert_eq!(next_of(&schedule, Utc::now()), *NEVER);
    }

    #[test]
    fn validate_cron_schedule_equals() {
        let system = ZoneId::system_default;
        let cron = |p: &str, z: ZoneId, s| CronSchedule::with_style(p, z, s).unwrap();
        assert_eq!(
            cron("* * * * *", system(), CronStyle::Unix),
            cron("* * * * *", system(), CronStyle::Unix)
        );
        assert_ne!(
            cron("1 * * * *", system(), CronStyle::Unix),
            cron("* * * * *", system(), CronStyle::Unix)
        );
        assert_ne!(
            cron("1 * * * *", zone("Europe/London"), CronStyle::Unix),
            cron("1 * * * *", zone("America/New_York"), CronStyle::Unix)
        );
        assert_ne!(
            cron("* * * * * *", system(), CronStyle::Spring53),
            cron("* * * * * *", system(), CronStyle::Spring)
        );
    }

    #[test]
    fn equals_and_hash_code() {
        // Java's EqualsVerifier test.
        let a = CronSchedule::with_zone("0 0 12 * * ?", ZoneId::utc()).unwrap();
        let b = CronSchedule::with_zone("0 0 12 * * ?", ZoneId::utc()).unwrap();
        let set: HashSet<CronSchedule> = [a.clone(), b.clone()].into();
        assert_eq!(set.len(), 1);
        assert_eq!(a, b);
    }

    #[test]
    fn it_reads_as_java_writes_it() {
        assert_eq!(
            CronSchedule::with_zone("0 0 12 * * ?", zone("Europe/Rome"))
                .unwrap()
                .to_string(),
            "CronSchedule pattern=0 0 12 * * ?, cronStyle=SPRING53, zone=Europe/Rome"
        );
    }

    #[test]
    fn it_is_deterministic() {
        assert!(
            CronSchedule::new("0 0 12 * * ?")
                .unwrap()
                .is_deterministic()
        );
    }

    #[test]
    fn it_exposes_what_it_was_built_with() {
        let schedule =
            CronSchedule::with_style("0 12 * * MON", zone("Europe/Rome"), CronStyle::Unix).unwrap();
        assert_eq!(schedule.pattern(), "0 12 * * MON");
        assert_eq!(schedule.zone(), &zone("Europe/Rome"));
        assert_eq!(schedule.cron_style(), CronStyle::Unix);
    }

    #[test]
    fn a_disabled_cron_refuses_to_give_a_time() {
        let disabled = CronSchedule::new("-").unwrap();
        let error = disabled
            .next_execution_time(&ExecutionComplete::simulated_success(Utc::now()))
            .unwrap_err();
        assert!(matches!(error, Error::UnsupportedOperation(_)));
        assert!(disabled.initial_execution_time(Utc::now()).is_err());
    }

    // The rules of each style, one at a time. Every expected time here is Java's answer, checked
    // with scripts/cron-oracle, except where a test says it is not.

    #[test]
    fn spring53_is_the_default_and_puts_seconds_first() {
        assert_eq!(CronStyle::default(), CronStyle::Spring53);
        assert_eq!(
            next(
                "0 0 12 * * ?",
                CronStyle::Spring53,
                "UTC",
                "2026-12-01T13:00:00Z"
            ),
            "2026-12-02T12:00:00Z"
        );
    }

    #[test]
    fn each_style_has_its_number_of_fields() {
        assert!(
            refusal("0 0 12 * *", CronStyle::Spring53)
                .contains("it has 5 fields; SPRING53 patterns have 6")
        );
        assert!(
            refusal("0 0 12 * * ?", CronStyle::Unix)
                .contains("it has 6 fields; UNIX patterns have 5")
        );
        assert!(refusal("0 0 12 * *", CronStyle::Quartz).contains("QUARTZ patterns have 6 or 7"));
        assert!(refusal("0 12 * * * *", CronStyle::Cron4j).contains("CRON4J patterns have 5"));
    }

    #[test]
    fn days_of_the_week_are_numbered_per_style() {
        // 2026-12-06 is a Sunday.
        let sunday = "2026-12-06T12:00:00Z";
        let after = "2026-12-01T13:00:00Z";
        assert_eq!(
            next("0 0 12 ? * 1", CronStyle::Quartz, "UTC", after),
            sunday
        );
        assert_eq!(
            next("0 0 12 ? * 0", CronStyle::Spring53, "UTC", after),
            sunday
        );
        assert_eq!(
            next("0 0 12 ? * 7", CronStyle::Spring53, "UTC", after),
            sunday
        );
        assert_eq!(next("0 12 * * 0", CronStyle::Unix, "UTC", after), sunday);
        assert_eq!(next("0 12 * * 7", CronStyle::Unix, "UTC", after), sunday);
        assert_eq!(next("0 12 * * 0", CronStyle::Cron4j, "UTC", after), sunday);
        assert!(refusal("0 12 * * 7", CronStyle::Cron4j).contains("out of range"));
        assert!(refusal("0 0 12 ? * 0", CronStyle::Quartz).contains("out of range"));
        // by name, the same in every style
        assert_eq!(
            next("0 0 12 ? * SUN", CronStyle::Quartz, "UTC", after),
            sunday
        );
        assert_eq!(
            next("0 0 12 ? * sun", CronStyle::Spring53, "UTC", after),
            sunday
        );
        assert_eq!(
            next("0 12 * * SUN", CronStyle::Cron4j, "UTC", after),
            sunday
        );
    }

    #[test]
    fn sunday_by_name_is_the_end_of_the_week_in_the_0_to_7_styles() {
        // As cron-utils: SUN is 7 in SPRING, SPRING53 and UNIX, so MON-SUN is the whole week and
        // SUN-MON wraps; in CRON4J it is 0, and in QUARTZ 1.
        let after = "2026-12-01T13:00:00Z"; // a Tuesday
        assert_eq!(
            times("0 0 12 ? * MON-SUN", CronStyle::Spring53, "UTC", after, 2),
            ["2026-12-02T12:00:00Z", "2026-12-03T12:00:00Z"]
        );
        assert_eq!(
            times("0 0 12 ? * 0-SUN", CronStyle::Spring, "UTC", after, 2),
            ["2026-12-02T12:00:00Z", "2026-12-03T12:00:00Z"]
        );
        assert_eq!(
            times("0 12 * * SUN-7", CronStyle::Unix, "UTC", after, 2),
            ["2026-12-06T12:00:00Z", "2026-12-13T12:00:00Z"]
        );
        assert!(
            refusal("0 12 * * SUN-MON", CronStyle::Unix)
                .contains("a range must go from low to high")
        );
        assert_eq!(
            times("0 12 * * SUN-MON", CronStyle::Cron4j, "UTC", after, 2),
            ["2026-12-06T12:00:00Z", "2026-12-07T12:00:00Z"]
        );
        assert!(
            refusal("0 12 * * MON-SUN", CronStyle::Cron4j)
                .contains("a range must go from low to high")
        );
        assert_eq!(
            times("0 0 12 ? * SUN-7", CronStyle::Quartz, "UTC", after, 2),
            ["2026-12-02T12:00:00Z", "2026-12-03T12:00:00Z"]
        );
    }

    #[test]
    fn a_step_from_7_starts_the_week_again_in_the_0_to_7_styles() {
        // As cron-utils: 7/2 is 0/2, Sunday, Tuesday, Thursday, Saturday.
        let after = "2026-12-01T13:00:00Z"; // a Tuesday
        assert_eq!(
            times("0 0 12 ? * 7/2", CronStyle::Spring53, "UTC", after, 3),
            [
                "2026-12-03T12:00:00Z",
                "2026-12-05T12:00:00Z",
                "2026-12-06T12:00:00Z"
            ]
        );
        assert_eq!(
            times("0 12 * * SUN/3", CronStyle::Unix, "UTC", after, 3),
            [
                "2026-12-02T12:00:00Z",
                "2026-12-05T12:00:00Z",
                "2026-12-06T12:00:00Z"
            ]
        );
        // QUARTZ's 7 is Saturday, and 7/2 just Saturday.
        assert_eq!(
            times("0 0 12 ? * 7/2", CronStyle::Quartz, "UTC", after, 2),
            ["2026-12-05T12:00:00Z", "2026-12-12T12:00:00Z"]
        );
        assert!(refusal("0 0 12 ? * 0-1/7", CronStyle::Spring53).contains("cannot step by 7"));
    }

    #[test]
    fn unix_runs_on_the_day_of_month_or_the_day_of_week_cron4j_on_both() {
        // Java: UNIX runs on every Monday and on the 1st; CRON4J only on a 1st that is a Monday.
        let after = "2026-12-01T13:00:00Z";
        assert_eq!(
            next("0 12 1 * MON", CronStyle::Unix, "UTC", after),
            "2026-12-07T12:00:00Z"
        );
        let unix =
            CronSchedule::with_style("0 12 1 * MON", ZoneId::utc(), CronStyle::Unix).unwrap();
        assert_eq!(
            next_of(&unix, at("2026-12-28T12:00:00Z")),
            at("2027-01-01T12:00:00Z"),
            "the 1st, a Friday"
        );
        assert_eq!(
            next("0 12 1 * MON", CronStyle::Cron4j, "UTC", after),
            "2027-02-01T12:00:00Z"
        );
        // A day field of `*` leaves the other to decide, in UNIX too.
        assert_eq!(
            next("0 12 * * MON", CronStyle::Unix, "UTC", after),
            "2026-12-07T12:00:00Z"
        );
        assert_eq!(
            next("0 12 */1 * MON", CronStyle::Unix, "UTC", after),
            "2026-12-07T12:00:00Z"
        );
    }

    #[test]
    fn cron4j_counts_its_day_of_month_steps_from_0() {
        // As cron-utils: CRON4J's day of month runs 0-31, and day 0 never comes.
        let after = "2026-10-12T13:00:00Z";
        assert_eq!(
            times("0 12 */10 * *", CronStyle::Cron4j, "UTC", after, 3),
            [
                "2026-10-20T12:00:00Z",
                "2026-10-30T12:00:00Z",
                "2026-11-10T12:00:00Z"
            ]
        );
        assert_eq!(
            times("0 12 0,15 * *", CronStyle::Cron4j, "UTC", after, 2),
            ["2026-10-15T12:00:00Z", "2026-11-15T12:00:00Z"]
        );
        // UNIX's day of month starts at 1
        assert_eq!(
            times("0 12 */10 * *", CronStyle::Unix, "UTC", after, 2),
            ["2026-10-21T12:00:00Z", "2026-10-31T12:00:00Z"]
        );
        assert!(refusal("0 12 0 * *", CronStyle::Cron4j).contains("there is no day 0"));
    }

    #[test]
    fn quartz_needs_exactly_one_question_mark() {
        for pattern in [
            "0 0 12 * * MON",
            "0 0 12 ? * ?",
            "0 0 12 1 * MON",
            "0 0 12 * * *",
        ] {
            assert!(
                refusal(pattern, CronStyle::Quartz).contains("exactly one of the day of month"),
                "{pattern}"
            );
        }
        assert!(
            CronSchedule::with_style("0 0 12 ? * MON", ZoneId::utc(), CronStyle::Quartz).is_ok()
        );
        assert!(CronSchedule::with_style("0 0 12 1 * ?", ZoneId::utc(), CronStyle::Quartz).is_ok());
    }

    #[test]
    fn spring_refuses_a_question_mark_in_both_day_fields() {
        // cron-utils accepts it, and never runs it.
        for style in [CronStyle::Spring, CronStyle::Spring53] {
            assert!(refusal("0 0 12 ? * ?", style).contains("cannot both be '?'"));
            assert!(CronSchedule::with_style("0 0 12 ? * *", ZoneId::utc(), style).is_ok());
        }
    }

    #[test]
    fn a_step_from_a_single_value_runs_to_the_end_of_the_field() {
        assert_eq!(
            next(
                "5/15 * * * * *",
                CronStyle::Spring53,
                "UTC",
                "2026-12-01T13:00:21Z"
            ),
            "2026-12-01T13:00:35Z"
        );
        assert_eq!(
            next(
                "0 0/5 14,18 * * ?",
                CronStyle::Quartz,
                "UTC",
                "2026-12-01T14:56:00Z"
            ),
            "2026-12-01T18:00:00Z"
        );
        assert_eq!(
            next(
                "0 0 12 ? * 1/2",
                CronStyle::Quartz,
                "UTC",
                "2026-12-01T13:00:00Z"
            ),
            "2026-12-03T12:00:00Z",
            "Sunday, Tuesday, Thursday, Saturday: the next is Thursday the 3rd"
        );
        assert_eq!(
            text("5/15 * * * * *", CronStyle::Spring53),
            "5,20,35,50 * * * * *"
        );
        assert_eq!(text("*/1 * * * * *", CronStyle::Spring53), "* * * * * *");
    }

    #[test]
    fn a_step_must_fit_the_field() {
        // As cron-utils: at most the field's highest value, and for the year the number of years.
        assert!(refusal("0/60 * * * * *", CronStyle::Spring53).contains("at most 59"));
        assert!(
            CronSchedule::with_style("0/59 * * * * *", ZoneId::utc(), CronStyle::Spring53).is_ok()
        );
        assert!(refusal("0 0 */24 * * *", CronStyle::Spring53).contains("at most 23"));
        assert!(refusal("0 0 0 1/32 * ?", CronStyle::Quartz).contains("at most 31"));
        assert!(refusal("0 0 0 1 1/13 ?", CronStyle::Quartz).contains("at most 12"));
        assert!(refusal("0 0 0 ? * 1/8", CronStyle::Quartz).contains("at most 7"));
        assert!(refusal("0 0 * * */7", CronStyle::Cron4j).contains("at most 6"));
        assert!(refusal("0 0 0 1 1 ? 1970/131", CronStyle::Quartz).contains("at most 130"));
        assert!(refusal("0 0 0 1 1 ? 2026/0", CronStyle::Quartz).contains("at least 1"));
    }

    #[test]
    fn a_week_range_may_wrap_past_saturday_but_not_in_unix_or_cron4j() {
        // FRI-MON is Friday, Saturday, Sunday, Monday.
        let after = "2026-12-01T13:00:00Z"; // a Tuesday
        for (pattern, style) in [
            ("0 0 12 ? * FRI-MON", CronStyle::Spring53),
            ("0 0 12 ? * FRI-MON", CronStyle::Spring),
            ("0 0 12 ? * FRI-MON", CronStyle::Quartz),
        ] {
            assert_eq!(
                times(pattern, style, "UTC", after, 4),
                [
                    "2026-12-04T12:00:00Z",
                    "2026-12-05T12:00:00Z",
                    "2026-12-06T12:00:00Z",
                    "2026-12-07T12:00:00Z"
                ],
                "{style}"
            );
        }
        assert!(
            refusal("0 12 * * FRI-MON", CronStyle::Unix)
                .contains("a range must go from low to high")
        );
        assert!(
            refusal("0 12 * * FRI-MON", CronStyle::Cron4j)
                .contains("a range must go from low to high")
        );
        assert!(refusal("0 0 12 ? * FRI-MON/2", CronStyle::Spring53).contains("low to high"));
    }

    #[test]
    fn other_ranges_must_go_from_low_to_high() {
        // cron-utils refuses these in UNIX and CRON4J, and in the other styles quietly reads
        // only the first value of the range (22-2 is 22 alone); refused in every style here.
        for (pattern, style) in [
            ("0 0 22-2 * * ?", CronStyle::Spring53),
            ("0 0 12 1 NOV-FEB ?", CronStyle::Quartz),
            ("0 22-2 * * *", CronStyle::Unix),
            ("55-5 * * * * *", CronStyle::Spring),
        ] {
            assert!(
                refusal(pattern, style).contains("a range must go from low to high"),
                "{pattern}"
            );
        }
    }

    #[test]
    fn a_star_in_a_list_is_every_value() {
        assert_eq!(
            text("0 0 4-6,* * * *", CronStyle::Spring53),
            format!(
                "0 0 {} * * *",
                (0..24).map(|h| h.to_string()).collect::<Vec<_>>().join(",")
            )
        );
        assert_eq!(
            times(
                "32 28 *,*/15,23 * 10 *",
                CronStyle::Spring53,
                "UTC",
                "2026-10-12T13:00:00Z",
                2
            ),
            ["2026-10-12T13:28:32Z", "2026-10-12T14:28:32Z"]
        );
    }

    #[test]
    fn specials_are_allowed_only_where_the_style_has_them() {
        assert!(refusal("0 0 12 L * ?", CronStyle::Spring).contains("'L' is not allowed"));
        assert!(refusal("0 12 L * *", CronStyle::Unix).contains("'L' is not allowed"));
        assert!(CronSchedule::with_style("0 12 L * *", ZoneId::utc(), CronStyle::Cron4j).is_ok());
        assert!(refusal("0 0 12 15W * ?", CronStyle::Spring).contains("'15W' is not allowed"));
        assert!(refusal("0 12 ? * MON", CronStyle::Unix).contains("'?' is not allowed"));
        assert!(refusal("0 12 * * MON#1", CronStyle::Unix).contains("'#' is not allowed"));
        assert!(refusal("0 0 12 ? * 5L", CronStyle::Spring).contains("'L' is not allowed"));
        assert!(refusal("? 0 12 * * *", CronStyle::Spring53).contains("'?' is not allowed"));
        assert!(refusal("0 12 L-2 * *", CronStyle::Cron4j).contains("'L-2' is not allowed"));
    }

    #[test]
    fn the_last_day_and_the_nearest_weekday() {
        let after = "2026-12-01T13:00:00Z";
        assert_eq!(
            next("0 0 12 L * ?", CronStyle::Spring53, "UTC", after),
            "2026-12-31T12:00:00Z"
        );
        assert_eq!(
            next("0 0 12 LW * ?", CronStyle::Quartz, "UTC", after),
            "2026-12-31T12:00:00Z"
        );
        // 2027-01-31 is a Sunday: the last weekday is Friday the 29th.
        assert_eq!(
            next(
                "0 0 12 LW * ?",
                CronStyle::Quartz,
                "UTC",
                "2026-12-31T13:00:00Z"
            ),
            "2027-01-29T12:00:00Z"
        );
        // 2026-11-15 is a Sunday: the weekday nearest the 15th is Monday the 16th.
        assert_eq!(
            next(
                "0 0 12 15W * ?",
                CronStyle::Quartz,
                "UTC",
                "2026-11-01T00:00:00Z"
            ),
            "2026-11-16T12:00:00Z"
        );
        assert_eq!(
            next("0 12 L * *", CronStyle::Cron4j, "UTC", after),
            "2026-12-31T12:00:00Z"
        );
    }

    #[test]
    fn days_before_the_last_day_of_the_month() {
        assert_eq!(
            times(
                "0 0 12 L-1 * ?",
                CronStyle::Quartz,
                "UTC",
                "2026-10-12T13:00:00Z",
                4
            ),
            [
                "2026-10-30T12:00:00Z",
                "2026-11-29T12:00:00Z",
                "2026-12-30T12:00:00Z",
                "2027-01-30T12:00:00Z"
            ]
        );
        // L-3 in February 2026 (28 days) is the 25th
        assert_eq!(
            times(
                "0 0 12 L-3 * ?",
                CronStyle::Spring53,
                "UTC",
                "2026-01-01T00:00:00Z",
                3
            ),
            [
                "2026-01-28T12:00:00Z",
                "2026-02-25T12:00:00Z",
                "2026-03-28T12:00:00Z"
            ]
        );
        // L-30 is the 1st of a 31-day month only
        assert_eq!(
            times(
                "0 0 12 L-30 * ?",
                CronStyle::Quartz,
                "UTC",
                "2026-10-12T13:00:00Z",
                3
            ),
            [
                "2026-12-01T12:00:00Z",
                "2027-01-01T12:00:00Z",
                "2027-03-01T12:00:00Z"
            ]
        );
        // every hour of the day, and not on the days around it
        assert_eq!(
            times(
                "0 0 * L-2 * ?",
                CronStyle::Quartz,
                "UTC",
                "2026-10-28T22:00:00Z",
                3
            ),
            [
                "2026-10-29T00:00:00Z",
                "2026-10-29T01:00:00Z",
                "2026-10-29T02:00:00Z"
            ]
        );
        assert!(refusal("0 0 12 L-31 * ?", CronStyle::Quartz).contains("never runs"));
        assert!(refusal("0 0 12 L-0 * ?", CronStyle::Quartz).contains("1 to 30"));
        assert!(
            refusal("0 0 12 L-3,15 * ?", CronStyle::Quartz).contains("cannot be part of a list")
        );
    }

    #[test]
    fn the_nth_and_the_last_weekday_of_the_month() {
        let after = "2026-12-01T13:00:00Z";
        // the first Monday: 2026-12-07
        assert_eq!(
            next("0 0 18 ? * 2#1", CronStyle::Quartz, "UTC", after),
            "2026-12-07T18:00:00Z"
        );
        assert_eq!(
            next("0 0 18 ? * MON#1", CronStyle::Spring53, "UTC", after),
            "2026-12-07T18:00:00Z"
        );
        assert_eq!(
            next("0 0 18 ? * 1#1", CronStyle::Spring, "UTC", after),
            "2026-12-07T18:00:00Z"
        );
        // the last Friday: 2026-12-25
        assert_eq!(
            next("0 15 10 ? * 6L", CronStyle::Quartz, "UTC", after),
            "2026-12-25T10:15:00Z"
        );
        assert_eq!(
            next("0 15 10 ? * 5L", CronStyle::Spring53, "UTC", after),
            "2026-12-25T10:15:00Z"
        );
        assert_eq!(
            next("0 15 10 ? * FRIL", CronStyle::Quartz, "UTC", after),
            "2026-12-25T10:15:00Z"
        );
        assert_eq!(
            next("0 15 10 ? * FRIL", CronStyle::Spring53, "UTC", after),
            "2026-12-25T10:15:00Z"
        );
        // cron-utils refuses a day by name before L in a list, and takes it by number
        assert!(refusal("0 15 10 ? * FRIL,2", CronStyle::Quartz).contains("as in '6L'"));
        assert_eq!(
            next("0 15 10 ? * 6L,2", CronStyle::Quartz, "UTC", after),
            "2026-12-07T10:15:00Z"
        );
    }

    #[test]
    fn l_alone_in_the_day_of_week_is_its_last_value() {
        // As cron-utils: 7, which is Saturday in QUARTZ and Sunday in SPRING53.
        let after = "2026-12-01T13:00:00Z";
        assert_eq!(
            next("0 0 12 ? * L", CronStyle::Quartz, "UTC", after),
            "2026-12-05T12:00:00Z"
        );
        assert_eq!(
            next("0 0 12 ? * L", CronStyle::Spring53, "UTC", after),
            "2026-12-06T12:00:00Z"
        );
        assert_eq!(
            times("0 0 12 ? * L,2", CronStyle::Quartz, "UTC", after, 2),
            ["2026-12-05T12:00:00Z", "2026-12-07T12:00:00Z"]
        );
    }

    #[test]
    fn specials_that_java_ignores_in_a_list_are_refused() {
        // cron-utils drops L and LW from a list of days of the month, and reads 15W there as 15.
        for pattern in ["0 0 12 L,15 * ?", "0 0 12 LW,15 * ?", "0 0 12 15W,1 * ?"] {
            assert!(
                refusal(pattern, CronStyle::Quartz).contains("cannot be part of a list"),
                "{pattern}"
            );
        }
        assert!(refusal("0 12 L,15 * *", CronStyle::Cron4j).contains("cannot be part of a list"));
    }

    #[test]
    fn forms_java_misreads_are_refused_with_the_reason() {
        assert!(
            refusal("0 0 12 15L * ?", CronStyle::Quartz).contains("write 'L' for the last day")
        );
        assert!(refusal("0 0 12 ? * L-2", CronStyle::Quartz).contains("'L-2' is not supported"));
        assert!(refusal("0 0 12 ? * 6#3#2", CronStyle::Quartz).contains("must be 1 to 5"));
        assert!(
            refusal("0 0 12 ? * ?,2", CronStyle::Quartz).contains("'?' cannot be part of a list")
        );
        assert!(
            refusal("1-5/2/3 * * * * ?", CronStyle::Quartz)
                .contains("the step after '/' must be a number")
        );
        assert!(refusal("0 0 12 +5 * ?", CronStyle::Quartz).contains("'+5' is not a value"));
    }

    #[test]
    fn several_patterns_in_one() {
        let after = "2026-12-01T13:00:00Z"; // a Tuesday
        assert_eq!(
            times(
                "0 0 12 ? * MON || 0 30 18 ? * FRI",
                CronStyle::Quartz,
                "UTC",
                after,
                3
            ),
            [
                "2026-12-04T18:30:00Z",
                "2026-12-07T12:00:00Z",
                "2026-12-11T18:30:00Z"
            ]
        );
        // alternatives field by field, in order: noon on Mondays, six on Fridays
        assert_eq!(
            times("0 0 12|18 ? * MON|FRI", CronStyle::Quartz, "UTC", after, 3),
            [
                "2026-12-04T18:00:00Z",
                "2026-12-07T12:00:00Z",
                "2026-12-11T18:00:00Z"
            ]
        );
        assert_eq!(
            times("0|30 0 12 * * *", CronStyle::Spring53, "UTC", after, 2),
            ["2026-12-02T12:00:00Z", "2026-12-02T12:00:30Z"]
        );
        assert!(
            refusal("0 0 12 1|15|20 * MON|FRI", CronStyle::Spring53).contains("fewer alternatives")
        );
        assert!(refusal("|| 0 0 12 * * ?", CronStyle::Quartz).contains("the pattern is empty"));
        assert!(refusal("0 0 12 * * ? || garbage", CronStyle::Quartz).contains("it has 1 fields"));
    }

    #[test]
    fn quartz_has_no_years_after_2099() {
        let after = "2026-12-01T13:00:00Z";
        assert_eq!(
            next("0 0 12 1 1 ? 2030", CronStyle::Quartz, "UTC", after),
            "2030-01-01T12:00:00Z"
        );
        let once = CronSchedule::with_style("0 0 12 1 1 ? 2030", ZoneId::utc(), CronStyle::Quartz)
            .unwrap();
        assert_eq!(next_of(&once, at("2030-01-01T12:00:00Z")), *NEVER);
        let yearly =
            CronSchedule::with_style("0 0 12 31 12 ?", ZoneId::utc(), CronStyle::Quartz).unwrap();
        assert_eq!(
            next_of(&yearly, at("2099-06-01T00:00:00Z")),
            at("2099-12-31T12:00:00Z")
        );
        assert_eq!(next_of(&yearly, at("2099-12-31T12:00:00Z")), *NEVER);
        assert!(
            refusal("0 0 12 1 1 ? 2100", CronStyle::Quartz).contains("out of range for the year")
        );
        assert!(
            refusal("0 0 12 1 1 ? 1969", CronStyle::Quartz).contains("out of range for the year")
        );
        // */10 counts from 1970, as in cron-utils
        assert_eq!(
            times(
                "0 0 0 1 1 ? */10",
                CronStyle::Quartz,
                "UTC",
                "1970-01-01T00:00:00Z",
                2
            ),
            ["1980-01-01T00:00:00Z", "1990-01-01T00:00:00Z"]
        );
    }

    #[test]
    fn a_time_more_than_100_years_ahead_is_no_time() {
        // As cron-utils, which looks no further.
        let far =
            CronSchedule::with_style("0 0 0 1 1 ? 2099", ZoneId::utc(), CronStyle::Quartz).unwrap();
        assert_eq!(next_of(&far, at("1971-01-01T00:00:00Z")), *NEVER);
        assert_eq!(
            next_of(&far, at("1999-01-01T00:00:00Z")),
            at("2099-01-01T00:00:00Z")
        );
    }

    #[test]
    fn spring53_nicknames() {
        let after = "2026-12-01T13:00:00Z"; // a Tuesday
        assert_eq!(
            next("@yearly", CronStyle::Spring53, "UTC", after),
            "2027-01-01T00:00:00Z"
        );
        assert_eq!(
            next("@annually", CronStyle::Spring53, "UTC", after),
            "2027-01-01T00:00:00Z"
        );
        assert_eq!(
            next("@monthly", CronStyle::Spring53, "UTC", after),
            "2027-01-01T00:00:00Z"
        );
        assert_eq!(
            next("@weekly", CronStyle::Spring53, "UTC", after),
            "2026-12-06T00:00:00Z"
        );
        assert_eq!(
            next("@daily", CronStyle::Spring53, "UTC", after),
            "2026-12-02T00:00:00Z"
        );
        assert_eq!(
            next("@midnight", CronStyle::Spring53, "UTC", after),
            "2026-12-02T00:00:00Z"
        );
        assert_eq!(
            next("@hourly", CronStyle::Spring53, "UTC", after),
            "2026-12-01T14:00:00Z"
        );
        assert!(refusal("@daily", CronStyle::Quartz).contains("only supported in SPRING53"));
        assert!(refusal("@reboot", CronStyle::Spring53).contains("not a nickname"));
    }

    #[test]
    fn whitespace_and_case_are_forgiven_as_in_java() {
        assert_eq!(
            text("  0\t0  12 * *   ? ", CronStyle::Spring53),
            "0 0 12 * * ?"
        );
        assert_eq!(
            text("0 0 12 ? jan,jul mon-fri", CronStyle::Spring53),
            "0 0 12 ? 1,7 1,2,3,4,5"
        );
    }

    #[test]
    fn malformed_patterns_are_refused() {
        for (pattern, style) in [
            ("", CronStyle::Spring53),
            ("   ", CronStyle::Spring53),
            ("0 0 12 1, * ?", CronStyle::Quartz),
            ("0 0 12 1,,2 * ?", CronStyle::Quartz),
            ("0 0 12 ,1 * ?", CronStyle::Quartz),
            ("0 0 12 1-5/2/3 * ?", CronStyle::Quartz),
            ("0 0 12 1-5-7 * ?", CronStyle::Quartz),
            ("0 0 12 */0 * ?", CronStyle::Quartz),
            ("0 0 12 ? * MONDAY", CronStyle::Quartz),
            ("0 0 12 ? * 2#6", CronStyle::Quartz),
            ("0 0 12 ? * 2#0", CronStyle::Quartz),
            ("60 0 12 * * ?", CronStyle::Spring53),
            ("0 0 24 * * ?", CronStyle::Spring53),
            ("0 0 12 32 * ?", CronStyle::Spring53),
            ("0 0 12 0 * ?", CronStyle::Spring53),
            ("0 0 12 * 13 ?", CronStyle::Spring53),
            ("0 0 12 ?,2 * ?", CronStyle::Spring53),
            ("0 0 12 * * \u{00e9}", CronStyle::Spring53),
            ("0 0 +5 * * ?", CronStyle::Spring53),
        ] {
            assert!(
                CronSchedule::with_style(pattern, ZoneId::utc(), style).is_err(),
                "{pattern:?} ({style}) was accepted"
            );
        }
    }

    #[test]
    fn a_refusal_names_the_pattern_and_the_style() {
        assert_eq!(
            refusal("0 0 12 L-31 * ?", CronStyle::Quartz),
            "Invalid QUARTZ cron pattern '0 0 12 L-31 * ?': 'L-31': no month has 32 days, so it \
             never runs"
        );
    }

    #[test]
    fn clock_changes() {
        // Amsterdam: 2026-03-29 02:00 -> 03:00, 2026-10-25 03:00 -> 02:00.
        // Every 30 minutes: the skipped half hours are skipped, the repeated ones run twice -
        // as Java.
        let every_half_hour =
            CronSchedule::with_zone("0 */30 * * * *", zone("Europe/Amsterdam")).unwrap();
        let mut t = at("2026-03-29T00:10:00Z");
        let mut seen = vec![];
        for _ in 0..4 {
            t = next_of(&every_half_hour, t);
            seen.push(java_fmt::instant(t));
        }
        assert_eq!(
            seen,
            [
                "2026-03-29T00:30:00Z",
                "2026-03-29T01:00:00Z",
                "2026-03-29T01:30:00Z",
                "2026-03-29T02:00:00Z"
            ]
        );
        let mut t = at("2026-10-25T00:10:00Z");
        let mut seen = vec![];
        for _ in 0..4 {
            t = next_of(&every_half_hour, t);
            seen.push(java_fmt::instant(t));
        }
        assert_eq!(
            seen,
            [
                "2026-10-25T00:30:00Z",
                "2026-10-25T01:00:00Z",
                "2026-10-25T01:30:00Z",
                "2026-10-25T02:00:00Z"
            ]
        );
        // A fixed time in the hour that happens twice runs once, the first time - as Java.
        let daily = CronSchedule::with_zone("0 30 2 * * *", zone("Europe/Amsterdam")).unwrap();
        assert_eq!(
            next_of(&daily, at("2026-10-24T12:00:00Z")),
            at("2026-10-25T02:30:00+02:00")
        );
        assert_eq!(
            next_of(&daily, at("2026-10-25T02:30:00+02:00")),
            at("2026-10-26T02:30:00+01:00")
        );
        // A fixed time in the hour that is skipped runs when the clocks reach 03:00. Java skips
        // that day (its next time is 2026-03-30T02:30+02:00); see docs/PORTING.md.
        assert_eq!(
            next_of(&daily, at("2026-03-28T12:00:00Z")),
            at("2026-03-29T03:00:00+02:00")
        );
        assert_eq!(
            next_of(&daily, at("2026-03-29T03:00:00+02:00")),
            at("2026-03-30T02:30:00+02:00")
        );
    }

    #[test]
    fn a_run_that_ended_mid_second_does_not_carry_the_fraction() {
        // Java gives 13:00:01.300 here (see docs/PORTING.md); the next whole second is the
        // same run, on the second.
        assert_eq!(
            next(
                "* * * * * *",
                CronStyle::Spring53,
                "UTC",
                "2026-12-01T13:00:00.300Z"
            ),
            "2026-12-01T13:00:01Z"
        );
        assert_eq!(
            next(
                "0 0 12 * * ?",
                CronStyle::Spring53,
                "UTC",
                "2026-12-01T11:59:59.999Z"
            ),
            "2026-12-01T12:00:00Z"
        );
    }

    #[test]
    fn styles_read_and_write_java_names() {
        for style in [
            CronStyle::Cron4j,
            CronStyle::Quartz,
            CronStyle::Unix,
            CronStyle::Spring,
            CronStyle::Spring53,
        ] {
            let json = serde_json::to_string(&style).unwrap();
            assert_eq!(json, format!("\"{}\"", style.name()));
            assert_eq!(serde_json::from_str::<CronStyle>(&json).unwrap(), style);
        }
    }

    #[test]
    fn java_splits_text_as_java_does() {
        assert_eq!(java_split("a||b", "||"), ["a", "b"]);
        assert_eq!(java_split("a||", "||"), ["a"]);
        assert_eq!(java_split("||a", "||"), ["", "a"]);
        assert_eq!(java_split("a", "|"), ["a"]);
        assert_eq!(java_split("", "|"), [""]);
        assert!(java_split("|", "|").is_empty());
        assert_eq!(java_split_whitespace(" a  b "), ["", "a", "b"]);
        assert!(java_split_whitespace("   ").is_empty());
    }

    /// ekbatan-py's test_quartz.py: QUARTZ, rule by rule, each with the answer Java gives
    /// (cron-utils 9.2.1, through ekbatan-py's oracle). Where the port differs on purpose (the
    /// "Cron" section of PORTING.md), the test says so and checks the port's answer.
    mod quartz {
        use super::*;

        /// A Monday afternoon: 2026-10-12T13:00:00Z.
        const MONDAY: &str = "2026-10-12T13:00:00Z";

        fn runs(pattern: &str, start: &str, count: usize) -> Vec<String> {
            let schedule =
                CronSchedule::with_style(pattern, ZoneId::utc(), CronStyle::Quartz).unwrap();
            let mut t = at(start);
            let mut found = Vec::new();
            for _ in 0..count {
                t = next_of(&schedule, t);
                if t == *NEVER {
                    break;
                }
                found.push(java_fmt::instant(t));
            }
            found
        }

        fn refused(pattern: &str) -> String {
            refusal(pattern, CronStyle::Quartz)
        }

        // ------------------------------------------------------------ day-of-week numbers

        #[test]
        fn one_is_sunday() {
            for (day, expected) in [
                ("1", "2026-10-18"), // Sunday
                ("2", "2026-10-19"), // Monday, not Tuesday
                ("3", "2026-10-13"),
                ("4", "2026-10-14"),
                ("5", "2026-10-15"),
                ("6", "2026-10-16"),
                ("7", "2026-10-17"), // Saturday
            ] {
                assert_eq!(
                    runs(&format!("0 0 12 ? * {day}"), MONDAY, 1),
                    [format!("{expected}T12:00:00Z")],
                    "{day}"
                );
            }
        }

        #[test]
        fn names_mean_what_the_numbers_mean() {
            for (name, number) in [
                ("SUN", 1),
                ("MON", 2),
                ("TUE", 3),
                ("WED", 4),
                ("THU", 5),
                ("FRI", 6),
                ("SAT", 7),
            ] {
                assert_eq!(
                    runs(&format!("0 0 12 ? * {name}"), MONDAY, 3),
                    runs(&format!("0 0 12 ? * {number}"), MONDAY, 3),
                    "{name}"
                );
            }
        }

        #[test]
        fn names_are_read_in_any_case() {
            assert_eq!(
                runs("0 0 12 ? * mon", MONDAY, 3),
                runs("0 0 12 ? * MON", MONDAY, 3)
            );
        }

        #[test]
        fn zero_and_eight_are_refused() {
            for day in ["0", "8"] {
                let reason = refused(&format!("0 0 12 ? * {day}"));
                assert!(reason.contains("out of range"), "{day}: {reason}");
            }
        }

        #[test]
        fn a_range() {
            assert_eq!(
                runs("0 0 12 ? * MON-FRI", "2026-10-16T13:00:00Z", 2),
                ["2026-10-19T12:00:00Z", "2026-10-20T12:00:00Z"]
            );
        }

        #[test]
        fn a_range_that_wraps_over_the_weekend() {
            assert_eq!(
                runs("0 0 12 ? * FRI-MON", MONDAY, 5),
                [
                    "2026-10-16T12:00:00Z",
                    "2026-10-17T12:00:00Z",
                    "2026-10-18T12:00:00Z",
                    "2026-10-19T12:00:00Z",
                    "2026-10-23T12:00:00Z"
                ]
            );
        }

        #[test]
        fn a_step_counts_from_its_start() {
            // 2/3: Monday, then every third day of the Quartz week (2, 5): Monday, Thursday
            assert_eq!(
                runs("0 0 12 ? * 2/3", MONDAY, 3),
                [
                    "2026-10-15T12:00:00Z",
                    "2026-10-19T12:00:00Z",
                    "2026-10-22T12:00:00Z"
                ]
            );
        }

        #[test]
        fn a_question_mark_in_a_list_is_refused() {
            // Java drops it from the day of week (`2,?` reads as `2`); refused here
            assert!(!refused("0 0 12 ? * 2,?").is_empty());
        }

        // ------------------------------------------------------------ day-of-week specials

        #[test]
        fn hash_is_the_kth_such_day_of_the_month() {
            assert_eq!(
                runs("0 0 12 ? * 6#3", MONDAY, 2),
                ["2026-10-16T12:00:00Z", "2026-11-20T12:00:00Z"]
            );
        }

        #[test]
        fn a_fifth_one_only_in_months_that_have_one() {
            assert_eq!(
                runs("0 0 12 ? * 2#5", MONDAY, 2),
                ["2026-11-30T12:00:00Z", "2027-03-29T12:00:00Z"]
            );
        }

        #[test]
        fn a_sixth_one_is_refused() {
            // Java takes `6#6` and never runs it; refused here, when the task is made
            assert!(!refused("0 0 12 ? * 6#6").is_empty());
        }

        #[test]
        fn a_second_hash_is_refused() {
            // Java reads only the first (`6#3#2` runs as `6#3`)
            assert!(!refused("0 0 12 ? * 6#3#2").is_empty());
        }

        #[test]
        fn nl_is_the_last_such_day_of_the_month() {
            assert_eq!(
                runs("0 0 12 ? * 6L", MONDAY, 2),
                ["2026-10-30T12:00:00Z", "2026-11-27T12:00:00Z"]
            );
        }

        #[test]
        fn l_alone_means_every_saturday() {
            // cron-utils: "L by itself simply means 7 or SAT"
            assert_eq!(
                runs("0 0 12 ? * L", MONDAY, 2),
                ["2026-10-17T12:00:00Z", "2026-10-24T12:00:00Z"]
            );
            // Java reads `L-2` in the day of week the same; refused here
            assert!(!refused("0 0 12 ? * L-2").is_empty());
        }

        #[test]
        fn a_list_is_a_true_union_specials_included() {
            assert_eq!(
                runs("0 0 12 ? * 6L,2", MONDAY, 3),
                [
                    "2026-10-19T12:00:00Z",
                    "2026-10-26T12:00:00Z",
                    "2026-10-30T12:00:00Z"
                ]
            );
        }

        #[test]
        fn a_wrapping_range_with_a_step_is_refused() {
            // cron-utils throws "Collection is empty" the first time it computes a day from it
            assert!(!refused("0 0 12 ? * 6-2/2").is_empty());
        }

        // ------------------------------------------------------------ day-of-month specials

        #[test]
        fn l_is_the_last_day() {
            assert_eq!(
                runs("0 0 12 L * ?", "2027-02-01T00:00:00Z", 2),
                ["2027-02-28T12:00:00Z", "2027-03-31T12:00:00Z"]
            );
        }

        #[test]
        fn l_in_february_follows_the_leap_years() {
            assert_eq!(
                runs("0 0 12 L 2 ?", "2027-03-01T00:00:00Z", 2),
                ["2028-02-29T12:00:00Z", "2029-02-28T12:00:00Z"]
            );
        }

        #[test]
        fn l_minus_n_counts_back_from_the_last_day() {
            assert_eq!(
                runs("0 0 12 L-3 * ?", MONDAY, 2),
                ["2026-10-28T12:00:00Z", "2026-11-27T12:00:00Z"]
            );
        }

        #[test]
        fn l_minus_n_before_the_first_does_not_run_that_month() {
            // `L-30` exists only in 31-day months, where it is the 1st
            assert_eq!(
                runs("0 0 12 L-30 * ?", MONDAY, 3),
                [
                    "2026-12-01T12:00:00Z",
                    "2027-01-01T12:00:00Z",
                    "2027-03-01T12:00:00Z"
                ]
            );
        }

        #[test]
        fn l_minus_31_is_refused() {
            // Java takes it and never runs it
            assert!(!refused("0 0 12 L-31 * ?").is_empty());
        }

        #[test]
        fn nl_in_the_day_of_month_is_refused() {
            // Java reads `15L` in the day of month as `L`
            assert!(!refused("0 0 12 15L * ?").is_empty());
        }

        #[test]
        fn lw_is_the_last_weekday() {
            // October 2026 ends on a Saturday, so Friday the 30th
            assert_eq!(
                runs("0 0 12 LW * ?", "2026-10-01T00:00:00Z", 3),
                [
                    "2026-10-30T12:00:00Z",
                    "2026-11-30T12:00:00Z",
                    "2026-12-31T12:00:00Z"
                ]
            );
        }

        #[test]
        fn w_moves_a_sunday_to_monday() {
            // 15 November 2026 is a Sunday
            assert_eq!(
                runs("0 0 12 15W * ?", "2026-11-01T00:00:00Z", 2),
                ["2026-11-16T12:00:00Z", "2026-12-15T12:00:00Z"]
            );
        }

        #[test]
        fn one_w_on_a_saturday_moves_forward_to_monday_the_3rd() {
            // 1 August 2026 is a Saturday; the Friday before is in another month
            assert_eq!(
                runs("0 0 12 1W * ?", "2026-08-01T00:00:00Z", 1),
                ["2026-08-03T12:00:00Z"]
            );
        }

        #[test]
        fn w_on_a_sunday_that_ends_the_month_moves_back_to_the_friday() {
            // cron-utils leaves it on the Sunday, and Java runs it then; Quartz's rule, kept here,
            // is that W stays in the month and on a weekday
            assert_eq!(
                runs("0 0 12 31W 1,3,5,7,8,10,12 ?", "2025-08-01T00:00:00Z", 1),
                ["2025-08-29T12:00:00Z"]
            );
            assert_eq!(
                runs("0 0 12 30W 4,6,9,11 ?", "2025-11-01T00:00:00Z", 1),
                ["2025-11-28T12:00:00Z"]
            );
        }

        #[test]
        fn w_past_the_end_of_a_month_skips_that_month() {
            // Java takes `31W`, runs it in October, and throws on reaching November
            assert_eq!(
                runs("0 0 12 31W * ?", "2026-10-01T00:00:00Z", 2),
                ["2026-10-30T12:00:00Z", "2026-12-31T12:00:00Z"]
            );
        }

        #[test]
        fn w_past_the_end_is_fine_when_no_short_month_is_in_range() {
            assert_eq!(
                runs("0 0 12 29W 2 ? 2028", "2026-01-01T00:00:00Z", 1),
                ["2028-02-29T12:00:00Z"]
            );
        }

        // ------------------------------------------------- readings that surprise, refused here

        #[test]
        fn l_in_a_day_of_month_list_is_refused() {
            // Java drops it: `L,15` runs on the 15th
            assert!(!refused("0 0 12 L,15 * ?").is_empty());
        }

        #[test]
        fn w_in_a_day_of_month_list_is_refused() {
            // Java reads `15W,1` as `15,1`, on a Sunday too
            assert!(!refused("0 0 12 15W,1 * ?").is_empty());
        }

        #[test]
        fn a_wrapping_range_is_refused() {
            // Java reads `22-2` as `22`, and `22-2,5` as `5`, and `NOV-FEB` as `NOV`
            for pattern in ["0 0 22-2 * * ?", "0 0 22-2,5 * * ?", "0 0 12 1 NOV-FEB ?"] {
                assert!(!refused(pattern).is_empty(), "{pattern}");
            }
        }

        #[test]
        fn a_second_step_is_refused() {
            // Java ignores it: `1-5/2/3` runs as `1-5/2`
            assert!(!refused("1-5/2/3 * * * * ?").is_empty());
        }

        #[test]
        fn lwlw_is_refused() {
            // Java reads it as `LW`
            assert!(!refused("0 0 12 LWLW * ?").is_empty());
        }

        // -------------------------------------------------------------------- the search

        #[test]
        fn the_next_time_is_a_whole_second() {
            // Java keeps a fraction when the next second matches (12:00:01.300, 12:00:02.300)
            assert_eq!(
                runs("* * * * * ?", "2026-10-12T12:00:00.300Z", 2),
                ["2026-10-12T12:00:01Z", "2026-10-12T12:00:02Z"]
            );
            assert_eq!(
                runs("0 0 12 * * ?", "2026-10-12T12:00:00.300Z", 1),
                ["2026-10-13T12:00:00Z"]
            );
        }

        #[test]
        fn a_start_on_a_match_moves_on() {
            assert_eq!(
                runs("0 0 12 * * ?", "2026-10-12T12:00:00Z", 1),
                ["2026-10-13T12:00:00Z"]
            );
        }

        #[test]
        fn nothing_after_2099() {
            assert!(runs("0 0 12 * * ?", "2099-12-31T12:00:00Z", 1).is_empty());
            assert!(runs("0 0 12 31 12 ? 2099", "2099-12-31T12:00:00Z", 1).is_empty());
        }

        #[test]
        fn nothing_more_than_100_years_ahead() {
            let start = "1985-06-15T00:00:00Z";
            assert_eq!(
                runs("0 0 12 1 1 ? 2085", start, 1),
                ["2085-01-01T12:00:00Z"]
            );
            assert!(runs("0 0 12 1 1 ? 2086", start, 1).is_empty());
        }

        // ------------------------------------------------------------- several patterns

        #[test]
        fn double_bar_takes_the_earliest() {
            assert_eq!(
                runs("0 0 12 ? * MON || 0 30 18 ? * FRI", MONDAY, 3),
                [
                    "2026-10-16T18:30:00Z",
                    "2026-10-19T12:00:00Z",
                    "2026-10-23T18:30:00Z"
                ]
            );
        }

        #[test]
        fn a_bar_inside_fields_makes_one_pattern_per_column() {
            // `12|18 ... MON|FRI` is `12 ... MON` and `18 ... FRI`, not every pairing
            assert_eq!(
                runs("0 0 12|18 ? * MON|FRI", MONDAY, 3),
                [
                    "2026-10-16T18:00:00Z",
                    "2026-10-19T12:00:00Z",
                    "2026-10-23T18:00:00Z"
                ]
            );
        }

        #[test]
        fn each_part_gives_a_whole_second() {
            // Java: the every-second part alone gives 12:00:01.300, the other 12:00:01, the
            // earlier wins; here both give whole seconds
            assert_eq!(
                runs("* * * * * ? || 1 0 12 * * ?", "2026-10-12T12:00:00.300Z", 1),
                ["2026-10-12T12:00:01Z"]
            );
        }

        // ------------------------------------------------------------------- refused

        #[test]
        fn where_java_refuses() {
            for pattern in [
                "0 0 12 * * *",           // both day fields set
                "0 0 12 ? * ?",           // neither
                "0 0 12 1 * ? 2030-2027", // a year range that wraps
                "0 0 12 * * ?,",          // a trailing comma
                "0 0 12 * *",             // five fields
                "@daily",                 // no nicknames in QUARTZ
                "0 0 12 ? * #3",
                "0 0 12 L-0 * ?",
                "5L * * * * ?",   // L outside the day fields
                "0 0 12 6#3 * ?", // # outside the day of week
            ] {
                assert!(!refused(pattern).is_empty(), "{pattern}");
            }
        }

        #[test]
        fn digits_that_are_not_ascii_are_refused() {
            // Java would read some of them; nobody writes them on purpose
            assert!(!refused("0 0 12 ? * \u{0662}").is_empty());
        }

        #[test]
        fn the_reason_is_in_the_message() {
            assert!(refused("0 0 12 * * *").contains("exactly one of the day of month"));
        }

        // ------------------------------------------------------------------- the years

        #[test]
        fn the_years_a_year_field_names_are_the_years_it_runs_in() {
            // ekbatan-py checks that its year search's "does it match" and "what comes next"
            // agree. Here the year goes to croner as a list of years, like any field, so this
            // checks the end result: chained from the end of 1969, the runs fall on exactly the
            // years named, within 1970-2099
            let years = |expression: &str, start: &str| -> Vec<i32> {
                runs(&format!("0 0 0 1 1 ? {expression}"), start, 200)
                    .iter()
                    .map(|time| time[..4].parse().unwrap())
                    .collect()
            };
            let from_1970 = |expression: &str| years(expression, "1969-12-31T00:00:00Z");
            assert_eq!(from_1970("*"), (1970..=2099).collect::<Vec<_>>());
            assert_eq!(from_1970("2026"), [2026]);
            assert_eq!(from_1970("2026-2030"), (2026..=2030).collect::<Vec<_>>());
            assert_eq!(
                from_1970("2026/4"),
                (2026..=2099).step_by(4).collect::<Vec<_>>()
            );
            assert_eq!(
                from_1970("*/10"),
                (1970..=2099).step_by(10).collect::<Vec<_>>()
            );
            // Java reads `/7` as `*/7` (the oracle's sweeps hold its answer)
            assert_eq!(
                from_1970("/7"),
                (1970..=2099).step_by(7).collect::<Vec<_>>()
            );
            assert_eq!(from_1970("1970/130"), [1970]);
            assert_eq!(from_1970("2026,2028,2031"), [2026, 2028, 2031]);
            assert_eq!(from_1970("2026-2040/3"), [2026, 2029, 2032, 2035, 2038]);
            assert_eq!(
                from_1970("2026-2030,2050"),
                [2026, 2027, 2028, 2029, 2030, 2050]
            );
            // more than 100 years after the end of 1969, so from closer
            assert_eq!(years("2099", "1999-12-31T00:00:00Z"), [2099]);
            // a year range that runs backwards: Java refuses it too
            assert!(!refused("0 0 0 1 1 ? 2040-2026/3").is_empty());
        }

        // ------------------------------------------------------------ what croner is given

        #[test]
        fn what_croner_is_given() {
            // Explicit values where cron-utils' reading and croner's could differ, as ekbatan-py
            // pins what croniter is given. The day-of-week numbers go to croner unchanged: it is
            // set to count from Sunday = 1, as QUARTZ does. One day field is always `?`, so
            // croner's rule for two set day fields never applies. The year is left out here.
            let given = |pattern: &str| {
                text(pattern, CronStyle::Quartz)
                    .split(' ')
                    .take(6)
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            assert_eq!(given("0 0 12 ? * 2"), "0 0 12 ? * 2");
            assert_eq!(given("0 0 12 ? * MON"), "0 0 12 ? * 2");
            assert_eq!(given("0 0 12 ? * 1,7"), "0 0 12 ? * 1,7");
            assert_eq!(given("0 0 12 ? * 6#3"), "0 0 12 ? * 6#3");
            assert_eq!(given("0 0 12 ? * 6L"), "0 0 12 ? * 6L");
            assert_eq!(given("0 0 12 ? * 6L,2"), "0 0 12 ? * 2,6L");
            assert_eq!(
                given("*/15 0 12 1/10 * ? 2027"),
                "0,15,30,45 0 12 1,11,21,31 * ?"
            );
            assert_eq!(
                text("*/15 0 12 1/10 * ? 2027", CronStyle::Quartz)
                    .split(' ')
                    .nth(6),
                Some("2027")
            );
            // croner knows `L` and `W`; `L-n` goes as the days it can be, and the month's own
            // length is checked around croner
            assert_eq!(given("0 0 12 L * ?"), "0 0 12 L * ?");
            assert_eq!(given("0 0 12 15W * ?"), "0 0 12 15W * ?");
            assert_eq!(given("0 0 12 L-3 * ?"), "0 0 12 25,26,27,28 * ?");
        }
    }
}
