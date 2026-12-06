//! Holds the cron schedules to Java's answers.
//!
//! `tests/cron_cases/*.jsonl.gz` hold what Java db-scheduler's cron engine (cron-utils 9.2.1)
//! answered for about 130,000 cases: a pattern in one of the five styles, a zone, a start, and
//! how many times to chain from it, each from the one before, as the scheduler does. They are
//! written by `scripts/cron-oracle/generate_fixtures.py`, which needs Java; these tests do not.
//!
//! Every case runs here. The answer must be Java's, or differ from it in one of the ways
//! `docs/PORTING.md` ("Cron") writes down. Each way is a [`Difference`], and each comes with a
//! check that the case really is of that kind: for a pattern Java misreads, the reading Java uses
//! must give exactly Java's times here; for a clock change, the times must sit where the zone's
//! rules say. A case no check explains fails the test, and so does a suite where too few cases
//! match Java exactly.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use chrono::{DateTime, Datelike, LocalResult, Offset, TimeDelta, TimeZone, Utc, Weekday};
use chrono_tz::Tz;
use db_scheduler::task::ExecutionComplete;
use db_scheduler::task::schedule::{CronSchedule, CronStyle, NEVER, Schedule};
use db_scheduler::{Instant, ZoneId};
use flate2::read::GzDecoder;

/// The ways an answer here may differ from Java's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Difference {
    /// A range that runs backwards outside the days of the week (`22-2`, `NOV-FEB`, `20-10/3`):
    /// cron-utils quietly reads only its first value, or nothing when it is one of a list.
    /// Refused here.
    BackwardsRange,
    /// `L`, `LW`, `L-n`, `nW` or `?` in a list of days: cron-utils drops `L`, `LW`, `L-n` and
    /// `?` there, and reads `15W` as 15 (so `L-3,15W` is the 15th). Refused here.
    SpecialInList,
    /// A piece that can never match - `L-31`, CRON4J's day 0, `5#6`, both day fields `?` -
    /// which cron-utils accepts and then never runs. Refused here.
    NeverMatches,
    /// A malformed piece cron-utils reads part of: `1-5/2/3` as `1-5/2`, `6#3#2` as `6#3`, `+5`
    /// as 5, `15WW` as `15W`, `5LL` as `5L`, `15L` as `L`, `L-2` in the day of week as `L`.
    /// Refused here.
    MisreadPiece,
    /// cron-utils throws while finding a time, for a pattern refused here.
    JavaThrowsWeRefuse,
    /// cron-utils throws when `29W`, `30W` or `31W` reaches a month without that day; such
    /// months are skipped here.
    JavaThrowsOnShortMonth,
    /// The run ended part-way through a second, and Java's next time keeps the fraction.
    Fraction,
    /// On the day the clocks go forward, Java skips the times in the hour of the change, even
    /// ones that exist (Lord Howe's 02:45, after its half-hour jump at 02:00). Here a time that
    /// exists runs, and one the clocks skip runs when they reach the new time.
    SpringForward,
    /// A time in the hour the clocks repeat, of a pattern that runs less often than every
    /// hour: Java runs it once; here on both passes.
    RepeatedHourBothPasses,
    /// A time in the hour the clocks repeat: here the first pass; Java, in some zones whose
    /// offset is not whole hours, such as Pacific/Chatham, the second.
    RepeatedHourLaterPass,
    /// `nW` when the n-th is the month's last day and a Sunday: Java keeps the Sunday; here it
    /// is the Friday before.
    WeekdayAtMonthEnd,
}

#[derive(serde::Deserialize)]
struct Case {
    style: CronStyle,
    pattern: String,
    zone: String,
    start: String,
    count: usize,
    java: String,
    why: Option<String>,
    gaps_ms: Option<Vec<i64>>,
}

enum Answer {
    Refused(String),
    Times { times: Vec<Instant>, ended: bool },
    Throws { times: Vec<Instant> },
}

enum Verdict {
    Same,
    Explained(BTreeSet<Difference>),
    Unexplained(String),
}

fn start_of(case: &Case) -> Instant {
    DateTime::parse_from_rfc3339(&case.start)
        .unwrap()
        .with_timezone(&Utc)
}

fn java_answer(case: &Case) -> Answer {
    let mut t = start_of(case);
    let mut times = vec![];
    for gap in case.gaps_ms.iter().flatten() {
        t += TimeDelta::milliseconds(*gap);
        times.push(t);
    }
    match case.java.as_str() {
        "ERR" => Answer::Refused(case.why.clone().unwrap_or_default()),
        "RUNERR" => Answer::Throws { times },
        "END" => Answer::Times { times, ended: true },
        _ => Answer::Times {
            times,
            ended: false,
        },
    }
}

fn our_answer(case: &Case, pattern: &str) -> Answer {
    let zone = ZoneId::of(&case.zone).unwrap();
    let schedule = match CronSchedule::with_style(pattern, zone, case.style) {
        Ok(schedule) => schedule,
        Err(e) => return Answer::Refused(reason(&e.to_string()).to_owned()),
    };
    let mut t = start_of(case);
    let mut times = vec![];
    for _ in 0..case.count {
        let next = schedule
            .next_execution_time(&ExecutionComplete::simulated_success(t))
            .unwrap();
        if next == *NEVER {
            return Answer::Times { times, ended: true };
        }
        times.push(next);
        t = next;
    }
    Answer::Times {
        times,
        ended: false,
    }
}

/// The reason in a refusal, after "Invalid STYLE cron pattern 'pattern': ".
fn reason(refusal: &str) -> &str {
    refusal
        .split_once("': ")
        .map_or(refusal, |(_, reason)| reason)
}

fn verdict(case: &Case) -> Verdict {
    let java = java_answer(case);
    let ours = our_answer(case, &case.pattern);
    let explained = |result: Result<BTreeSet<Difference>, String>| match result {
        Ok(classes) if classes.is_empty() => Verdict::Same,
        Ok(classes) => Verdict::Explained(classes),
        Err(why) => Verdict::Unexplained(why),
    };
    match (&java, &ours) {
        (Answer::Refused(_), Answer::Refused(_)) => Verdict::Same,
        (Answer::Throws { .. }, Answer::Refused(_)) => {
            Verdict::Explained([Difference::JavaThrowsWeRefuse].into())
        }
        (Answer::Refused(why), Answer::Times { .. }) => {
            Verdict::Unexplained(format!("Java refuses it ({why}); it runs here"))
        }
        (Answer::Throws { times: java }, Answer::Times { times: ours, ended }) => {
            if !has_late_w(&case.pattern) {
                return Verdict::Unexplained(
                    "Java throws while finding a time; it runs here".into(),
                );
            }
            // Java's times up to the month it threw at must be ours.
            let ours = &ours[..ours.len().min(java.len())];
            explained(
                compare(case, java, false, ours, *ended && ours.len() < java.len()).map(
                    |mut classes| {
                        classes.insert(Difference::JavaThrowsOnShortMonth);
                        classes
                    },
                ),
            )
        }
        (
            Answer::Times {
                times: java,
                ended: java_ended,
            },
            Answer::Times { times: ours, ended },
        ) => explained(compare(case, java, *java_ended, ours, *ended)),
        (
            Answer::Times {
                times: java,
                ended: java_ended,
            },
            Answer::Refused(_),
        ) => explained(
            explain_refusal(case, java, *java_ended).and_then(|classes| {
                if classes.is_empty() {
                    Err("refused here for no known reason".into())
                } else {
                    Ok(classes)
                }
            }),
        ),
        (_, Answer::Throws { .. }) => unreachable!("nothing throws here"),
    }
}

// --- times that differ -------------------------------------------------------------------------

/// Walks both chains and names each place they part; fails at one no difference explains.
fn compare(
    case: &Case,
    java: &[Instant],
    java_ended: bool,
    ours: &[Instant],
    ours_ended: bool,
) -> Result<BTreeSet<Difference>, String> {
    let tz: Tz = case.zone.parse().unwrap();
    let mut classes = BTreeSet::new();
    let (mut i, mut j) = (0, 0);
    while i < ours.len() && j < java.len() {
        let (here, there) = (ours[i], java[j]);
        if here == there {
            i += 1;
            j += 1;
        } else if here.timestamp() == there.timestamp() && here.timestamp_subsec_nanos() == 0 {
            classes.insert(Difference::Fraction);
            i += 1;
            j += 1;
        } else if here < there && java_skips_near_forward_change(tz, here) {
            classes.insert(Difference::SpringForward);
            i += 1;
        } else if here < there && is_second_pass(tz, here) {
            classes.insert(Difference::RepeatedHourBothPasses);
            i += 1;
        } else if first_and_second_pass(tz, here, there) {
            classes.insert(Difference::RepeatedHourLaterPass);
            i += 1;
            j += 1;
        } else if there < here && java_keeps_month_end_sunday(case, tz, there) {
            // here, the Friday before was before the start
            classes.insert(Difference::WeekdayAtMonthEnd);
            j += 1;
        } else if weekday_at_month_end(case, tz, here, there) {
            classes.insert(Difference::WeekdayAtMonthEnd);
            i += 1;
            j += 1;
        } else {
            return Err(format!(
                "time {i}: Java {}, here {}{}",
                there.to_rfc3339(),
                here.to_rfc3339(),
                context(java, ours, j, i)
            ));
        }
    }
    if i < ours.len() && java_ended {
        return Err(format!(
            "Java ran out after {} times; here there are more{}",
            java.len(),
            context(java, ours, j, i)
        ));
    }
    if j < java.len() && ours_ended {
        return Err(format!(
            "ran out here after {} times; Java has more{}",
            ours.len(),
            context(java, ours, j, i)
        ));
    }
    Ok(classes)
}

fn context(java: &[Instant], ours: &[Instant], j: usize, i: usize) -> String {
    let show = |times: &[Instant], at: usize| {
        let from = at.saturating_sub(2).min(times.len());
        times[from..(at + 3).min(times.len())]
            .iter()
            .map(|t| t.to_rfc3339())
            .collect::<Vec<_>>()
            .join(" ")
    };
    format!(
        "\n        Java: {}\n        here: {}",
        show(java, j),
        show(ours, i)
    )
}

fn offset_seconds(tz: Tz, t: Instant) -> i32 {
    t.with_timezone(&tz).offset().fix().local_minus_utc()
}

/// On the day the clocks go forward, Java skips the times in the hour the change happens in:
/// 02:30 in Amsterdam (02:00 -> 03:00), but also 02:45 on Lord Howe (02:00 -> 02:30) and 02:00
/// and 02:30 in Pacific/Chatham (02:45 -> 03:45), times that do exist. Here those run, and a time
/// the clocks skip runs at the moment of the change. True when `t` is such a time.
fn java_skips_near_forward_change(tz: Tz, t: Instant) -> bool {
    let Some(change) = forward_change_near(tz, t) else {
        return false;
    };
    if t == change {
        return true;
    }
    let before = offset_seconds(tz, change - TimeDelta::seconds(1));
    let gap_start = change.naive_utc() + TimeDelta::seconds(i64::from(before));
    let hour = gap_start
        .date()
        .and_hms_opt(chrono::Timelike::hour(&gap_start), 0, 0)
        .unwrap();
    let local = t.with_timezone(&tz).naive_local();
    local >= hour && local < hour + TimeDelta::hours(1)
}

/// The moment the clocks went forward within a day of `t`, if they did.
fn forward_change_near(tz: Tz, t: Instant) -> Option<Instant> {
    let step = TimeDelta::minutes(15);
    let mut at = t - TimeDelta::hours(26);
    while at < t + TimeDelta::hours(26) {
        let (lo_offset, next) = (offset_seconds(tz, at), at + step);
        if offset_seconds(tz, next) > lo_offset {
            let (mut lo, mut hi) = (at, next);
            while hi - lo > TimeDelta::seconds(1) {
                let mid = lo + (hi - lo) / 2;
                if offset_seconds(tz, mid) > lo_offset {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            return Some(hi);
        }
        at = next;
    }
    None
}

/// `t`'s wall-clock time happened once already, earlier the same night: `t` is its second pass.
fn is_second_pass(tz: Tz, t: Instant) -> bool {
    let local = t.with_timezone(&tz).naive_local();
    matches!(tz.from_local_datetime(&local),
        LocalResult::Ambiguous(_, later) if later.with_timezone(&Utc) == t)
}

fn first_and_second_pass(tz: Tz, first: Instant, second: Instant) -> bool {
    let local = first.with_timezone(&tz).naive_local();
    matches!(tz.from_local_datetime(&local),
        LocalResult::Ambiguous(a, b) if a.with_timezone(&Utc) == first && b.with_timezone(&Utc) == second)
}

/// `t` is a Sunday that ends its month, and the pattern has `nW` for that day.
fn java_keeps_month_end_sunday(case: &Case, tz: Tz, t: Instant) -> bool {
    let local = t.with_timezone(&tz);
    is_last_day_of_month(tz, t)
        && local.weekday() == Weekday::Sun
        && pieces(&case.pattern).any(|piece| piece == format!("{}W", local.day()))
}

/// Java keeps `nW` on a Sunday that ends the month; here it is the Friday before.
fn weekday_at_month_end(case: &Case, tz: Tz, here: Instant, there: Instant) -> bool {
    let (here, there) = (here.with_timezone(&tz), there.with_timezone(&tz));
    let last_day = there
        .date_naive()
        .succ_opt()
        .is_some_and(|d| d.month() != there.month());
    last_day
        && there.weekday() == Weekday::Sun
        && here.naive_local() == there.naive_local() - TimeDelta::days(2)
        && pieces(&case.pattern).any(|piece| piece == format!("{}W", there.day()))
}

fn has_late_w(pattern: &str) -> bool {
    pieces(pattern).any(|piece| matches!(piece.as_str(), "29W" | "30W" | "31W"))
}

/// The pattern's items, upper-case, split at anything but letters and digits.
fn pieces(pattern: &str) -> impl Iterator<Item = String> + '_ {
    pattern
        .split(|c: char| !c.is_ascii_alphanumeric())
        .map(str::to_ascii_uppercase)
}

// --- patterns refused here ---------------------------------------------------------------------

/// Java gives times for a pattern refused here. Rebuild the reading Java uses, one refused piece
/// at a time; that reading must then give Java's times here.
fn explain_refusal(
    case: &Case,
    java: &[Instant],
    java_ended: bool,
) -> Result<BTreeSet<Difference>, String> {
    let tz: Tz = case.zone.parse().unwrap();
    let mut pattern = if case.pattern.contains('@') {
        case.pattern.clone()
    } else {
        case.pattern.to_ascii_uppercase()
    };
    let mut classes = BTreeSet::new();
    let mut skips_last_days = false;
    for _ in 0..12 {
        match our_answer(case, &pattern) {
            Answer::Refused(why) => {
                let reading = java_reading(&pattern, case.style, &why)?;
                classes.insert(reading.class);
                skips_last_days |= reading.skips_last_days;
                match reading.pattern {
                    Some(next) => pattern = next,
                    None => {
                        return if java.is_empty() && java_ended {
                            Ok(classes)
                        } else {
                            Err(format!(
                                "{:?}: Java's reading of {pattern:?} never runs, but Java gives \
                                 times",
                                reading.class
                            ))
                        };
                    }
                }
            }
            Answer::Times { times, ended } => {
                let times: Vec<Instant> = if skips_last_days {
                    times
                        .into_iter()
                        .filter(|t| !is_last_day_of_month(tz, *t))
                        .collect()
                } else {
                    times
                };
                let more = compare(case, java, java_ended, &times, ended)
                    .map_err(|why| format!("read as Java does ({pattern:?}): {why}"))?;
                classes.extend(more);
                return Ok(classes);
            }
            Answer::Throws { .. } => unreachable!("nothing throws here"),
        }
    }
    Err(format!("still refused after 12 rewrites: {pattern:?}"))
}

fn is_last_day_of_month(tz: Tz, t: Instant) -> bool {
    let local = t.with_timezone(&tz).date_naive();
    local
        .succ_opt()
        .is_some_and(|next| next.month() != local.month())
}

/// What a refusal here stands for in Java.
struct Reading {
    class: Difference,
    /// The pattern as Java reads it; None when that never matches.
    pattern: Option<String>,
    /// Java's reading also skips the days that end a month.
    skips_last_days: bool,
}

const DAY_OF_MONTH: usize = 3;
const MONTH: usize = 4;
const DAY_OF_WEEK: usize = 5;

fn java_reading(pattern: &str, style: CronStyle, reason: &str) -> Result<Reading, String> {
    let piece = reason.split('\'').nth(1).unwrap_or("");
    let unexplained = || Err(format!("refused here ({reason}); Java gives times"));
    let skips_last_days = Cell::new(false);
    let reading = |class: Difference, pattern: Option<String>| {
        Ok(Reading {
            class,
            pattern,
            skips_last_days: skips_last_days.get(),
        })
    };
    // the field holding the refused piece, changed as Java reads it
    let change = |change: &dyn Fn(&str, usize) -> Option<String>| {
        rewrite(pattern, style, reason, piece, change)
    };
    // the piece replaced by `with` when it is the whole field; a list read as Java reads lists
    let alone_or_list = |with: Option<&str>| {
        change(&|field: &str, kind: usize| {
            if field.contains(',') {
                java_list_reading(field, kind, style)
            } else {
                with.map(str::to_owned)
            }
        })
    };
    // the piece replaced by `with` wherever it is; None drops it
    let replace = |with: Option<&str>| {
        change(&|field: &str, _| {
            let items: Vec<&str> = field
                .split(',')
                .filter_map(|i| if i == piece { with } else { Some(i) })
                .collect();
            (!items.is_empty()).then(|| items.join(","))
        })
    };
    if reason.contains("cannot both be '?'") || reason.contains("there is no day 0") {
        // that part never runs; in `a || b`, the others still do
        let rest = in_refused_part(pattern, style, reason, &|_| Ok(None))?;
        return reading(Difference::NeverMatches, rest);
    }
    if reason.contains("must go from low to high") {
        // 22-2 and 20-10/3 are read as 22 and 20; with a step, a day of month is skipped in the
        // months it is the last day of; in a list, nothing
        let first = piece.split(['-', '/']).next().unwrap_or(piece);
        let rewritten = change(&|field: &str, kind: usize| {
            if field.contains(',') {
                java_list_reading(field, kind, style)
            } else {
                if kind == DAY_OF_MONTH && piece.contains('/') {
                    skips_last_days.set(true);
                }
                Some(first.to_owned())
            }
        })?;
        return reading(Difference::BackwardsRange, rewritten);
    }
    if reason.contains("write the day as a number") {
        return unexplained(); // FRIL in a list: Java refuses those too
    }
    if reason.contains("cannot be part of a list") {
        let rewritten = change(&|field: &str, kind: usize| java_list_reading(field, kind, style))?;
        return reading(Difference::SpecialInList, rewritten);
    }
    if reason.contains("never runs") {
        return reading(Difference::NeverMatches, replace(None)?);
    }
    if reason.contains("the number after '#' must be 1 to 5") {
        let parts: Vec<&str> = piece.split('#').collect();
        if parts.len() > 2 {
            let misread = format!("{}#{}", parts[0], parts[1]);
            return reading(Difference::MisreadPiece, replace(Some(&misread))?);
        }
        return reading(Difference::NeverMatches, replace(None)?);
    }
    if reason.contains("write 'L' for the last day of the month") {
        // 15L is L alone; in a list, 15
        return reading(Difference::MisreadPiece, alone_or_list(Some("L"))?);
    }
    if reason.contains("is not supported in the day of week") && piece.starts_with("L-") {
        return reading(Difference::MisreadPiece, replace(Some("L"))?);
    }
    if reason.contains("the step after '/' must be a number") {
        // 1-5/2/3 is 1-5/2; 1-5/MON steps by MON's number
        let mut parts = piece.split('/');
        let (start, step) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let step = day_number(step, style).map_or_else(|| step.to_owned(), |n| n.to_string());
        let misread = format!("{start}/{step}");
        return reading(Difference::MisreadPiece, replace(Some(&misread))?);
    }
    if reason.contains("is not a value of") {
        // +5 is 5, 15WW is 15W, LWLW is LW, 5LL is 5L
        let (from, to) = if let Some(number) = piece.strip_prefix('+') {
            (piece.to_owned(), number.to_owned())
        } else if let Some(day) = piece.strip_suffix("WW") {
            (piece.to_owned(), format!("{day}W"))
        } else if piece == "LWLW" {
            (piece.to_owned(), "LW".to_owned())
        } else if piece.ends_with('L') {
            (format!("{piece}L"), piece.to_owned())
        } else {
            return unexplained();
        };
        if !pattern.contains(&from) {
            return unexplained();
        }
        return reading(
            Difference::MisreadPiece,
            Some(pattern.replacen(&from, &to, 1)),
        );
    }
    unexplained()
}

/// A list as cron-utils reads it, every item at once: `?` dropped; in the day of month, `L`,
/// `LW` and `L-n` dropped, and `15W` and `15L` read as 15; outside the day of week, a range that
/// runs backwards dropped (and one with a step in the day of week). None when nothing is left.
fn java_list_reading(field: &str, kind: usize, style: CronStyle) -> Option<String> {
    let items: Vec<&str> = field
        .split(',')
        .filter_map(|item| {
            if item == "?" {
                return None;
            }
            if kind == DAY_OF_MONTH {
                if matches!(item, "L" | "LW") || item.starts_with("L-") {
                    return None;
                }
                if let Some(day) = item.strip_suffix('W').or_else(|| item.strip_suffix('L')) {
                    return Some(day);
                }
            }
            // a week range may wrap past Saturday, but not with a step (Java throws on those
            // once it gets to them)
            if runs_backwards(item, kind, style) && (kind != DAY_OF_WEEK || item.contains('/')) {
                return None;
            }
            Some(item)
        })
        .collect();
    (!items.is_empty()).then(|| items.join(","))
}

fn runs_backwards(item: &str, kind: usize, style: CronStyle) -> bool {
    let range = item.split('/').next().unwrap_or(item);
    let Some((from, to)) = range.split_once('-') else {
        return false;
    };
    match (value_of(from, kind, style), value_of(to, kind, style)) {
        (Some(from), Some(to)) => from > to,
        _ => false,
    }
}

fn value_of(text: &str, kind: usize, style: CronStyle) -> Option<u32> {
    if let Ok(number) = text.parse() {
        return Some(number);
    }
    match kind {
        MONTH => [
            "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
        ]
        .iter()
        .position(|m| *m == text)
        .map(|i| i as u32 + 1),
        DAY_OF_WEEK => day_number(text, style),
        _ => None,
    }
}

fn day_number(name: &str, style: CronStyle) -> Option<u32> {
    let i = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"]
        .iter()
        .position(|d| *d == name)? as u32;
    Some(match style {
        CronStyle::Quartz => i + 1,
        CronStyle::Cron4j => i,
        _ if i == 0 => 7,
        _ => i,
    })
}

const FIELD_NAMES: [&str; 7] = [
    "the seconds",
    "the minutes",
    "the hours",
    "the day of month",
    "the month",
    "the day of week",
    "the year",
];

/// `pattern` with `change` made to the field the refusal names, or else the first field holding
/// `item`; `change` gets the field and its kind (0 for the seconds .. 6 for the year). For
/// `a || b`, in the part that is refused. Ok(None) when nothing is left of the pattern: Java's
/// reading then never matches.
fn rewrite(
    pattern: &str,
    style: CronStyle,
    reason: &str,
    item: &str,
    change: &dyn Fn(&str, usize) -> Option<String>,
) -> Result<Option<String>, String> {
    in_refused_part(pattern, style, reason, &|part| {
        let mut fields: Vec<String> = part.split_whitespace().map(str::to_owned).collect();
        // five-field patterns have no seconds
        let skip = usize::from(fields.len() == 5);
        let named = FIELD_NAMES
            .iter()
            .enumerate()
            .filter_map(|(i, name)| reason.find(name).map(|at| (at, i)))
            .min()
            .and_then(|(_, i)| i.checked_sub(skip))
            .filter(|i| *i < fields.len());
        let holds = |field: &String| field.split(',').any(|i| i == item);
        let target = named
            .filter(|i| holds(&fields[*i]))
            .or_else(|| fields.iter().position(holds))
            .ok_or_else(|| format!("no field of {part:?} holds {item:?}"))?;
        Ok(change(&fields[target], target + skip).map(|field| {
            fields[target] = field;
            fields.join(" ")
        }))
    })
}

/// `pattern` with `change` made to the part of `a || b` that is refused for `reason` (to the
/// whole pattern when it has no parts); a part changed to None is dropped. Ok(None) when no part
/// is left.
fn in_refused_part(
    pattern: &str,
    style: CronStyle,
    reason: &str,
    change: &dyn Fn(&str) -> Result<Option<String>, String>,
) -> Result<Option<String>, String> {
    if !pattern.contains("||") {
        return change(pattern);
    }
    let mut out = vec![];
    let mut done = false;
    for part in java_split(pattern, "||") {
        let refused_for_this = matches!(
            CronSchedule::with_style(part, ZoneId::utc(), style),
            Err(e) if reason_of(&e.to_string()) == reason
        );
        if !done && refused_for_this {
            done = true;
            if let Some(part) = in_refused_part(part, style, reason, change)? {
                out.push(part);
            }
        } else {
            out.push(part.trim().to_owned());
        }
    }
    if !done {
        return Err(format!("no part of {pattern:?} is refused for {reason:?}"));
    }
    Ok((!out.is_empty()).then(|| out.join(" || ")))
}

fn reason_of(refusal: &str) -> &str {
    reason(refusal)
}

/// Java's `String.split`: the pieces, less the empty ones at the end.
fn java_split<'a>(text: &'a str, separator: &str) -> Vec<&'a str> {
    let mut pieces: Vec<&str> = text.split(separator).collect();
    while pieces.last() == Some(&"") {
        pieces.pop();
    }
    pieces
}

// --- the suites --------------------------------------------------------------------------------

fn load(suite: &str) -> Vec<Case> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/cron_cases")
        .join(format!("{suite}.jsonl.gz"));
    BufReader::new(GzDecoder::new(File::open(path).unwrap()))
        .lines()
        .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
        .collect()
}

/// Runs a suite and prints what it found. Fails on any case no difference explains, and when
/// fewer than `same_as_java` cases match Java exactly: the count when this was written, so a
/// change that turns a case that matched into one that differs, even in a known way, shows.
fn check(suite: &str, same_as_java: usize) {
    let cases = load(suite);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let verdicts: Vec<Verdict> = std::thread::scope(|scope| {
        let handles: Vec<_> = cases
            .chunks(cases.len().div_ceil(threads))
            .map(|part| scope.spawn(move || part.iter().map(verdict).collect::<Vec<_>>()))
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    });
    let mut same = 0;
    let mut by_difference: BTreeMap<Difference, usize> = BTreeMap::new();
    let mut unexplained = vec![];
    for (case, verdict) in cases.iter().zip(&verdicts) {
        match verdict {
            Verdict::Same => same += 1,
            Verdict::Explained(classes) => {
                for class in classes {
                    *by_difference.entry(*class).or_default() += 1;
                }
            }
            Verdict::Unexplained(why) => unexplained.push(format!(
                "{} {:?} in {} from {}: {why}",
                case.style, case.pattern, case.zone, case.start
            )),
        }
    }
    let mut report = format!("{suite}: {} cases, {same} as Java", cases.len());
    for (class, count) in &by_difference {
        write!(report, ", {count} {class:?}").unwrap();
    }
    println!("{report}");
    assert!(
        unexplained.is_empty(),
        "{suite}: {} cases differ from Java in no known way, for example:\n{}",
        unexplained.len(),
        unexplained
            .iter()
            .take(30)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert!(
        same >= same_as_java,
        "{suite}: {same} of {} cases match Java exactly; there were {same_as_java}",
        cases.len()
    );
}

#[test]
fn the_catalogue_of_each_style_matches_java() {
    check("catalogue", 18112);
}

#[test]
fn zones_with_odd_offsets_match_java() {
    check("zones", 1584);
}

#[test]
fn clock_changes_match_java_or_differ_as_written_down() {
    check("clocks", 6719);
}

#[test]
fn every_field_swept_matches_java() {
    check("sweeps", 36205);
}

#[test]
fn the_calendar_specials_match_java() {
    check("calendar", 520);
}

#[test]
fn random_patterns_match_java() {
    check("fuzz", 53883);
}

/// A guard on the case files themselves: every kind of answer Java gives is well represented, in
/// every style. ekbatan-py's `test_the_cases_cover_every_outcome`.
#[test]
fn the_cases_cover_every_kind_of_java_answer() {
    let mut counts: std::collections::HashMap<(CronStyle, String), usize> =
        std::collections::HashMap::new();
    for suite in ["catalogue", "zones", "clocks", "sweeps", "calendar", "fuzz"] {
        for case in load(suite) {
            *counts.entry((case.style, case.java)).or_default() += 1;
        }
    }
    let count =
        |style: CronStyle, java: &str| counts.get(&(style, java.to_owned())).copied().unwrap_or(0);
    for style in [
        CronStyle::Quartz,
        CronStyle::Spring,
        CronStyle::Spring53,
        CronStyle::Unix,
        CronStyle::Cron4j,
    ] {
        assert!(count(style, "OK") > 10_000, "{style:?} times: {counts:?}");
        assert!(
            count(style, "ERR") > 8_000,
            "{style:?} refusals: {counts:?}"
        );
        assert!(count(style, "END") >= 50, "{style:?} endings: {counts:?}");
    }
    // Java throws while finding a time (`31W` reaching a short month, a range with a step that
    // wraps) only in the styles that have `W` and such ranges
    for style in [CronStyle::Quartz, CronStyle::Spring, CronStyle::Spring53] {
        assert!(count(style, "RUNERR") > 300, "{style:?} throws: {counts:?}");
    }
    // QUARTZ's last year, 2099, ends many of its chains
    assert!(count(CronStyle::Quartz, "END") > 10_000, "{counts:?}");
}
