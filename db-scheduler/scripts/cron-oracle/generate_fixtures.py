#!/usr/bin/env python3
"""Record what Java db-scheduler's cron engine computes, for `tests/cron_oracle.rs`.

Runs every case through `CronOracle` (cron-utils 9.2.1, the library Java db-scheduler's
CronSchedule reads cron patterns with, each time chained from the one before) and writes the
answers to `tests/cron_cases/*.jsonl.gz`, so the tests need no Java. All five cron styles, six
suites:

- catalogue - `tests/cron_cases/<style>-catalogue.txt`, written by hand, one feature per section,
              each pattern from many starts (fractions, leap days, month ends, 1971, 2099);
- zones     - everyday patterns in zones with odd offsets, away from clock changes;
- clocks    - patterns around the days the clocks change, in zones that change them in
              different ways: at 02:00, at midnight, by 30 minutes, a whole day skipped;
- sweeps    - values, ranges and steps of every field, one field at a time;
- calendar  - the day-of-month and day-of-week specials, over a full 28-year calendar cycle;
- fuzz      - random patterns from a grammar that mixes valid and broken pieces, seeded.

    python3 scripts/cron-oracle/generate_fixtures.py            # write
    python3 scripts/cron-oracle/generate_fixtures.py --check    # compare with what is written
    python3 scripts/cron-oracle/generate_fixtures.py clocks     # one suite

Needs a JDK; see run.sh. Each case records Java's outcome: refused (`ERR`, with the exception's
class), throws while computing (`RUNERR`, with the times it gave before), or the times (`OK`;
`END` when cron-utils ran out, which db-scheduler turns into NEVER). Times are kept as the
milliseconds from each one to the next (from the start, for the first): exact, and small.

The suites are ekbatan-py's QUARTZ suites (its scripts/quartz-oracle), widened to every style.
"""

from __future__ import annotations

import argparse
import gzip
import json
import random
import subprocess
import sys
from datetime import UTC, datetime, timedelta
from pathlib import Path
from zoneinfo import ZoneInfo

HERE = Path(__file__).resolve().parent
ORACLE = HERE / "run.sh"
CASES = HERE.parent.parent / "tests" / "cron_cases"

STYLES = ["QUARTZ", "SPRING53", "SPRING", "UNIX", "CRON4J"]
SIX_FIELDS = {"QUARTZ", "SPRING53", "SPRING"}

# --- starts ----------------------------------------------------------------------------------

CATALOGUE_STARTS = [
    "2026-10-12T13:00:00Z",  # a Monday afternoon
    "2026-10-12T12:00:00.300Z",  # a fraction, on a second many patterns match
    "2026-10-12T12:00:00Z",  # exactly on a match
    "2027-02-26T23:59:59Z",  # end of a short February
    "2028-02-27T12:00:00Z",  # into a leap day
    "2024-02-29T12:00:00.999Z",  # on a leap day, with a fraction
    "2026-12-31T23:59:58Z",  # the year rolls over
    "2029-06-30T00:00:00Z",
    "2030-03-01T00:00:00Z",
    "2031-08-15T06:30:30.250Z",
    "2026-03-31T12:00:00Z",  # a 31st, into a 30-day month
    "2027-05-31T00:00:00Z",
    "2028-12-31T12:00:00Z",
    "2098-12-31T23:00:00Z",  # QUARTZ runs out at 2099
    "2099-12-31T23:59:59Z",
    "1971-01-01T00:00:00Z",  # cron-utils looks only 100 years ahead
    "1985-06-15T00:00:00Z",
    *[f"2026-11-0{d}T00:00:00Z" for d in range(2, 9)],  # one start on each weekday
]
CATALOGUE_COUNT = 12

ZONES = ["Europe/Amsterdam", "America/New_York", "Asia/Kolkata", "Asia/Tehran",
         "Australia/Lord_Howe", "Pacific/Chatham", "America/St_Johns", "Asia/Kathmandu"]
# Mid-winter and mid-summer, so that six runs of a daily pattern never meet a clock change.
ZONE_STARTS = ["2026-01-10T10:20:30.400Z", "2026-07-10T03:00:00Z", "2027-01-15T22:00:00Z"]
ZONE_COUNT = 6

FUZZ_STARTS = ["2026-10-12T13:00:00Z", "2028-02-27T12:00:00.300Z", "2098-12-30T00:00:00Z",
               "1970-01-01T00:00:00Z"]
FUZZ_COUNT = 6
FUZZ_PATTERNS = 3000  # per style


# --- the oracle ------------------------------------------------------------------------------


def millis(iso: str) -> int:
    """An ISO time (any offset, `Z` too) as milliseconds since 1970 UTC."""
    moment = datetime.fromisoformat(iso).astimezone(UTC)
    whole = int((moment.replace(microsecond=0) - datetime(1970, 1, 1, tzinfo=UTC)).total_seconds())
    return whole * 1000 + moment.microsecond // 1000


def escape(pattern: str) -> str:
    return pattern.replace("\\", "\\\\").replace("\t", "\\t").replace("\n", "\\n")


Row = tuple[str, str, str, str, int]  # style, pattern, zone, start, count


def run_oracle(rows: list[Row]) -> list[dict]:
    text = "".join(f"{s}\t{escape(p)}\t{z}\t{t}\t{n}\n" for s, p, z, t, n in rows)
    lines = subprocess.run(
        [str(ORACLE)], input=text, capture_output=True, text=True, check=True
    ).stdout.split("\n")
    if len(lines) < len(rows):
        sys.exit(f"the oracle answered {len(lines)} of {len(rows)} cases")
    out = []
    for (_, _, _, start, _), line in zip(rows, lines, strict=False):
        fields = line.split("\t")
        # Only the exception's class is kept: its message is not stable from run to run (the
        # JVM drops the messages of exceptions it throws often).
        if fields[0] == "ERR":
            out.append({"java": "ERR", "why": fields[1]})
            continue
        if fields[0] == "RUNERR":
            why, times = fields[1].split(":")[0], fields[2:]
        else:
            why, times = None, fields[1:]
        previous, gaps = millis(start), []
        for time in times:
            now = millis(time)
            gaps.append(now - previous)
            previous = now
        answer = {"java": fields[0], "gaps_ms": gaps}
        if why:
            answer["why"] = why
        out.append(answer)
    return out


# --- style-neutral patterns ------------------------------------------------------------------

DAY_NAMES = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"]
MONTH_NAMES = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"]


def in_style(neutral: str, style: str) -> str | None:
    """A "sec min hour dom month dow" pattern (days of the week by name) written in `style`, or
    None when the style cannot say it (a second other than 0 in a five-field style)."""
    sec, minute, hour, dom, month, dow = neutral.split(" ")
    if style == "QUARTZ":
        if dow == "*":
            dow = "?"
        elif dom == "*":
            dom = "?"
    if style in SIX_FIELDS:
        return " ".join([sec, minute, hour, dom, month, dow])
    if sec != "0":
        return None
    return " ".join([minute, hour, dom, month, dow])


# --- suites ----------------------------------------------------------------------------------


def catalogue() -> list[Row]:
    rows = []
    for style in STYLES:
        for line in (CASES / f"{style.lower()}-catalogue.txt").read_text().splitlines():
            if line.strip() and not line.startswith("#"):
                rows += [(style, line, "UTC", s, CATALOGUE_COUNT) for s in CATALOGUE_STARTS]
    return rows


ZONE_PATTERNS = {
    "QUARTZ": [
        "0 0 12 * * ?", "0 30 9 ? * MON-FRI", "0 15 10 ? * 6L", "0 0 12 L * ?", "0 0 12 LW * ?",
        "0 0 12 15W * ?", "0 0 18 ? * 2#1", "0 0 12 1 JAN,JUL ?", "0 */20 9-17 * * ?",
        "30 45 11 L-2 * ?", "0 0 12 ? * 1", "0 0 12 ? * 7", "0 0 12 1 * ? 2026", "0 0 12 ? * L",
        "0 0 20 1/5 * ?", "0 0 9 ? * 2-6/2", "0 0 12 ? * MON || 0 0 13 ? * TUE",
    ],
    "SPRING53": [
        "0 0 12 * * *", "0 30 9 * * MON-FRI", "0 15 10 ? * 5L", "0 0 12 L * ?", "0 0 12 LW * ?",
        "0 0 12 15W * ?", "0 0 18 ? * 1#1", "0 0 12 1 JAN,JUL ?", "0 */20 9-17 * * *",
        "30 45 11 L * ?", "0 0 12 ? * 0", "0 0 12 ? * 7", "0 0 20 1/5 * ?", "0 0 9 ? * 1-5/2",
        "@daily", "@hourly", "@weekly", "0 0 12 13 * FRI",
    ],
    "SPRING": [
        "0 0 12 * * *", "0 30 9 * * MON-FRI", "0 0 18 ? * 1#1", "0 0 12 1 JAN,JUL ?",
        "0 */20 9-17 * * *", "0 0 12 ? * 0", "0 0 12 ? * 7", "0 0 20 1/5 * ?",
        "0 0 9 ? * 1-5/2", "0 0 12 13 * FRI",
    ],
    "UNIX": [
        "0 12 * * *", "30 9 * * MON-FRI", "0 12 1 * *", "0 18 1 * MON", "*/20 9-17 * * *",
        "0 12 * * 0", "0 12 * * 7", "0 20 1/5 * *", "0 9 * * 1-5/2", "45 11 15 JAN,JUL *",
        "0 12 13 * FRI",
    ],
    "CRON4J": [
        "0 12 * * *", "30 9 * * MON-FRI", "0 12 L * *", "0 18 1-7 * MON", "*/20 9-17 * * *",
        "0 12 * * 0", "0 20 1/5 * *", "0 9 * * 1-5/2", "45 11 15 JAN,JUL *", "0 12 13 * FRI",
    ],
}


def zones() -> list[Row]:
    return [(style, p, z, s, ZONE_COUNT) for style in STYLES for p in ZONE_PATTERNS[style]
            for z in ZONES for s in ZONE_STARTS]


# Zones that change their clocks in different ways, and the years to look in.
CLOCK_ZONES = [
    ("Europe/Amsterdam", 2026),  # 02:00 -> 03:00, 03:00 -> 02:00
    ("America/New_York", 2026),  # 02:00 -> 03:00, 02:00 -> 01:00
    ("Europe/London", 2026),  # 01:00 -> 02:00, 02:00 -> 01:00
    ("Australia/Lord_Howe", 2026),  # by 30 minutes: 02:00 -> 02:30, 02:00 -> 01:30
    ("Pacific/Chatham", 2026),  # +12:45 <-> +13:45, at 02:45 / 03:45
    ("America/Santiago", 2026),  # at midnight: 00:00 does not happen, or happens twice
    ("America/Havana", 2026),  # at midnight too
    ("America/St_Johns", 2026),  # -03:30 <-> -02:30
    ("Asia/Tehran", 2021),  # at midnight, the last years Iran changed its clocks
    ("Pacific/Apia", 2011),  # a whole day skipped: there was no 30 December 2011 in Samoa
]

CLOCK_PATTERNS = [
    # fixed times: in the hour that is skipped or repeated, at its edges, at midnight
    "0 30 2 * * *", "0 0 2 * * *", "0 59 1 * * *", "0 0 3 * * *", "0 30 1 * * *",
    "0 45 2 * * *", "0 0 0 * * *", "0 30 0 * * *", "0 0 23 * * *", "0 30 23 * * *",
    "0 0 1 * * *", "30 0 2 * * *", "59 59 1 * * *", "0 15 3 * * *",
    # a fixed time on some days only
    "0 0 2 * * SUN", "0 30 2 * * SAT,SUN", "0 0 0 * * SUN", "0 0 2 1 * *",
    # several times a day
    "0 0 * * * *", "0 30 * * * *", "0 */15 * * * *", "0 */30 * * * *", "0 15,45 * * * *",
    "0 0 */2 * * *", "0 0 1-3 * * *", "0 30 2,4 * * *", "0 30 2,3 * * *", "0 0 0-2 * * *",
    "0 0 2-3 * * *", "0 30 1,2 * * *", "0 0 22-2 * * *", "0 30 0/6 * * *", "0 0 9 * * MON-FRI",
    "0 0 12 * * *", "0 5 * * * *",
]
# Every minute or second in the changing hours: long chains, from closer to the change.
CLOCK_DENSE_PATTERNS = ["0 * 1-3 * * *", "0 * 0 * * *", "0 * 23 * * *", "*/20 * 2 * * *"]


def transitions(zone: str, year: int) -> list[datetime]:
    """The instants in `year` at which the zone's offset from UTC changes."""
    tz = ZoneInfo(zone)
    found = []
    t = datetime(year, 1, 1, tzinfo=UTC)
    step = timedelta(hours=1)
    while t.year == year:
        if t.astimezone(tz).utcoffset() != (t + step).astimezone(tz).utcoffset():
            low, high = t, t + step
            while high - low > timedelta(seconds=1):
                mid = low + (high - low) / 2
                if mid.astimezone(tz).utcoffset() == low.astimezone(tz).utcoffset():
                    low = mid
                else:
                    high = mid
            found.append(high.replace(microsecond=0))
        t += step
    return found


def iso(moment: datetime) -> str:
    return moment.astimezone(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")


def clocks() -> list[Row]:
    rows = []
    for zone, year in CLOCK_ZONES:
        for change in transitions(zone, year):
            day_before = [change - timedelta(hours=27), change - timedelta(hours=3)]
            for neutral in CLOCK_PATTERNS:
                for style in STYLES:
                    pattern = in_style(neutral, style)
                    if pattern:
                        rows += [(style, pattern, zone, iso(s), 24) for s in day_before]
            for neutral in CLOCK_DENSE_PATTERNS:
                for style in STYLES:
                    pattern = in_style(neutral, style)
                    if pattern:
                        rows.append((style, pattern, zone, iso(change - timedelta(hours=2)), 200))
            # a fraction, as a run that took a little while leaves behind
            for neutral in ["0 */15 * * * *", "0 30 2 * * *", "0 0 * * * *"]:
                for style in STYLES:
                    pattern = in_style(neutral, style)
                    if pattern:
                        start = change - timedelta(hours=2, milliseconds=-250)
                        rows.append((style, pattern, zone,
                                     start.astimezone(UTC).strftime("%Y-%m-%dT%H:%M:%S.%fZ")[:-4]
                                     + "Z", 24))
    return rows


def forms(low: int, high: int, names: list[str], seed: str, sample: int | None) -> list[str]:
    """The ways to write one field: values just outside, every value, ranges (some wrapping),
    steps, and random mixes."""
    values = list(range(low, high + 1))
    rng = random.Random(seed)
    out = [str(v) for v in [low - 1, high + 1, *values]]
    pairs = [f"{a}-{b}" for a in values for b in values]
    steps = [f"{a}/{b}" for a in values for b in range(high - low + 3)]
    if sample is not None:
        pairs, steps = rng.sample(pairs, min(sample, len(pairs))), rng.sample(steps, min(sample, len(steps)))
    out += pairs + steps
    out += ["*", "*/1", "/5", "*/0", f"*/{high - low + 1}", f"*/{high - low + 2}"]
    for _ in range(200 if sample else 400):
        a, b = rng.choice(values), rng.choice(values)
        out.append(f"{a}-{b}/{rng.randint(1, high - low + 1)}")
    for _ in range(150 if sample else 300):
        k = rng.randint(2, 4)
        out.append(",".join(rng.choice([str(rng.choice(values)),
                                        f"{rng.choice(values)}-{rng.choice(values)}",
                                        f"{rng.choice(values)}/{rng.randint(1, 9)}"])
                            for _ in range(k)))
    return out + names


MONTH_FORMS = ["JAN", "FEB", "DEC", "jan", "JAN-MAR", "NOV-FEB", "JAN/3", "MAR-DEC/2", "FEB,AUG",
               "JUN-JUN", "MAR-FEB"]
DAY_FORMS = ["SUN", "MON", "SAT", "mon", "MON-FRI", "FRI-MON", "SAT-SUN", "SUN-SAT", "MON/2",
             "MON-FRI/2", "FRI-MON/2", "TUE,THU", "SUN,SAT"]


def sweeps() -> list[Row]:
    """Each field on its own, the others fixed, from a start one run of the field fits after."""
    rows: list[Row] = []
    # QUARTZ, as ekbatan-py sweeps it: seconds in full, minutes sampled (the same code reads
    # them), every year form
    rows += [("QUARTZ", f"{f} 0 0 1 1 ? 2030", "UTC", "2029-12-31T23:59:59Z", 61)
             for f in forms(0, 59, [], "0-59", None)]
    minutes = forms(0, 59, [], "0-59", None)
    rows += [("QUARTZ", f"0 {f} 0 1 1 ? 2030", "UTC", "2029-12-31T23:59:59Z", 61)
             for f in random.Random("minutes").sample(minutes, 900)]
    rows += [("QUARTZ", f"0 0 {f} 1 1 ? 2030", "UTC", "2029-12-31T23:59:59Z", 25)
             for f in forms(0, 23, [], "0-23", None)]
    rows += [("QUARTZ", f"0 0 0 1 {f} ? 2030", "UTC", "2029-12-31T23:59:59Z", 13)
             for f in forms(1, 12, MONTH_FORMS, "1-12", None)]
    rng = random.Random("years")
    years = ["1969", "1970", "2099", "2100", "*", "2026", "2026-2030", "2030-2026", "2026/4",
             "*/10", "1970/130", "1970/131", "2026,2028,2031", "2026-2040/3", "2040-2026/3",
             "2026-2030,2050", "2099-2099", "*/1", "/7", "2026/0"]
    years += [f"{rng.randint(1965, 2105)}-{rng.randint(1965, 2105)}" for _ in range(150)]
    years += [f"{rng.randint(1970, 2099)}/{rng.randint(1, 40)}" for _ in range(150)]
    rows += [("QUARTZ", f"0 0 0 1 1 ? {f}", "UTC", "1970-01-01T00:00:00Z", 131) for f in years]
    rows += [("QUARTZ", f"0 0 0 {f} * ?", "UTC", "2028-01-20T00:00:00Z", 60)
             for f in forms(1, 31, [], "1-31", None)]
    rows += [("QUARTZ", f"0 0 0 ? * {f}", "UTC", "2026-10-12T00:00:00Z", 90)
             for f in forms(1, 7, DAY_FORMS, "1-7", None)]
    # The other styles: a sample of each field's forms (the field code is shared, so the
    # samples are for the style's own ranges and rules).
    for style in ["SPRING53", "SPRING"]:
        rows += [(style, f"{f} * * * * *", "UTC", "2029-12-31T23:59:30Z", 61)
                 for f in forms(0, 59, [], f"{style}-s", 300)]
        rows += [(style, f"0 {f} * * * *", "UTC", "2029-12-31T23:59:59Z", 61)
                 for f in forms(0, 59, [], f"{style}-m", 300)]
        rows += [(style, f"0 0 {f} * * *", "UTC", "2029-12-31T23:59:59Z", 25)
                 for f in forms(0, 23, [], f"{style}-h", None)]
        rows += [(style, f"0 0 0 1 {f} *", "UTC", "2029-12-31T23:59:59Z", 13)
                 for f in forms(1, 12, MONTH_FORMS, f"{style}-mo", None)]
        rows += [(style, f"0 0 0 {f} * ?", "UTC", "2028-01-20T00:00:00Z", 60)
                 for f in forms(1, 31, [], f"{style}-dom", 400)]
        rows += [(style, f"0 0 0 ? * {f}", "UTC", "2026-10-12T00:00:00Z", 60)
                 for f in forms(0, 7, DAY_FORMS, f"{style}-dow", None)]
    for style in ["UNIX", "CRON4J"]:
        dow_high = 7 if style == "UNIX" else 6
        rows += [(style, f"{f} * * * *", "UTC", "2029-12-31T23:59:00Z", 61)
                 for f in forms(0, 59, [], f"{style}-m", 300)]
        rows += [(style, f"0 {f} * * *", "UTC", "2029-12-31T23:59:59Z", 25)
                 for f in forms(0, 23, [], f"{style}-h", None)]
        rows += [(style, f"0 0 1 {f} *", "UTC", "2029-12-31T23:59:59Z", 13)
                 for f in forms(1, 12, MONTH_FORMS, f"{style}-mo", None)]
        rows += [(style, f"0 0 {f} * *", "UTC", "2028-01-20T00:00:00Z", 60)
                 for f in forms(1, 31, [], f"{style}-dom", 400)]
        rows += [(style, f"0 0 * * {f}", "UTC", "2026-10-12T00:00:00Z", 60)
                 for f in forms(0, dow_high, DAY_FORMS, f"{style}-dow", None)]
    return rows


def calendar_suite() -> list[Row]:
    """The specials, from 2026 on: a full cycle of weekdays and leap years."""
    start = "2026-01-01T00:00:00Z"
    rows: list[Row] = []
    # QUARTZ, as ekbatan-py
    specials = ["L", "LW", "15L", "L-0", "L-32"]
    specials += [f"L-{n}" for n in range(1, 32)]
    specials += [f"{n}W" for n in range(33)]
    specials += [f"{n}L" for n in (1, 15, 28, 31)]
    specials += ["LW,15", "L,1", "L-3,15W", "15W,16W", "1W-5", "W", "LW5", "5LW", "1WW", "LWLW"]
    rows += [("QUARTZ", f"0 0 12 {f} * ?", "UTC", start, 400) for f in specials]
    rows += [("QUARTZ", f"0 0 12 {n}W {m} ?", "UTC", start, 400)
             for n in (29, 30, 31) for m in ("1,3,5,7,8,10,12", "1", "4,6,9,11", "2")]
    rows += [("QUARTZ", f"0 0 12 29W 2 ? {y}", "UTC", start, 30)
             for y in ("2028", "2028,2032,2036", "2028/4", "2027")]
    weekdays = [f"{d}#{k}" for d in range(9) for k in range(9)]
    weekdays += [f"{d}L" for d in range(9)]
    weekdays += ["L", "L-1", "L-7", "L-8", "MONL", "SATL", "SUNL", "MON#2", "SUN#5", "FRI#3,MON#1",
                 "6L,2", "6L,6#1", "2#1,2#3,2#5", "1-7", "L,2", "?,2", "6#3#2", "2/3,6L"]
    rows += [("QUARTZ", f"0 0 12 ? * {f}", "UTC", start, 400) for f in weekdays]
    # SPRING53: the same specials, Sunday as 0 (and 7)
    rows += [("SPRING53", f"0 0 12 {f} * ?", "UTC", start, 400) for f in specials]
    rows += [("SPRING53", f"0 0 12 {n}W {m} ?", "UTC", start, 400)
             for n in (29, 30, 31) for m in ("1,3,5,7,8,10,12", "4,6,9,11", "2")]
    weekdays53 = [f"{d}#{k}" for d in range(9) for k in range(7)]
    weekdays53 += [f"{d}L" for d in range(9)]
    weekdays53 += ["L", "MONL", "SATL", "SUNL", "MON#2", "SUN#5", "FRI#3,MON#1", "5L,1",
                   "1#1,1#3,1#5", "L,1", "5#3,5L", "1/2,5L"]
    rows += [("SPRING53", f"0 0 12 ? * {f}", "UTC", start, 400) for f in weekdays53]
    # both day fields: both must match
    for dom in ["1", "13", "L", "15W", "1-7", "LW", "29"]:
        for dow in ["MON", "FRI", "5L", "1#1", "SUN", "0-7"]:
            rows.append(("SPRING53", f"0 0 12 {dom} * {dow}", "UTC", start, 60))
    # SPRING: # only
    rows += [("SPRING", f"0 0 12 ? * {d}#{k}", "UTC", start, 400) for d in range(9) for k in range(7)]
    rows += [("SPRING", f"0 0 12 {dom} * {dow}", "UTC", start, 60)
             for dom in ["1", "13", "1-7", "29"] for dow in ["MON", "FRI", "1#1", "SUN", "0-7"]]
    # CRON4J: L in the day of month; both day fields must match
    rows += [("CRON4J", f"0 12 {dom} * {dow}", "UTC", start, 60)
             for dom in ["L", "1", "13", "1-7", "29", "L,15", "*"]
             for dow in ["*", "0", "1", "5", "6", "1-5", "0,6"]]
    rows += [("CRON4J", f"0 12 L {m} *", "UTC", start, 60) for m in ["*", "2", "2,4", "1-12/2"]]
    # UNIX: either day field may match
    rows += [("UNIX", f"0 12 {dom} * {dow}", "UTC", start, 100)
             for dom in ["1", "13", "1-7", "29", "31", "1,15", "*/10", "*"]
             for dow in ["*", "0", "1", "5", "7", "1-5", "0,6", "*/2"]]
    return rows


# --- fuzz ------------------------------------------------------------------------------------

GARBAGE = ["", "-", "/", ",", "#", "X", "5-", "-5", "/5", "5/", "1-5/2/3", "1--5", "1-5-7", "*/",
           "**", "?*", "L/2", "5-L", "L-", "1-?", "+5", "05", "007", "1,,2", ",1", "5#", "#5",
           "99999999999", "1-5/", "MONDAY", "M", "?5", "5?", "L5", "5LL", "W5", "5W5", "LWLW"]


def fuzz_field(rng: random.Random, low: int, high: int, names: list[str], extra: list) -> str:
    def value() -> str:
        roll = rng.random()
        if roll < 0.03:
            return str(rng.choice([low - 1, high + 1, 0, 60, 100]))
        if names and roll < 0.25:
            name = rng.choice(names)
            return name.lower() if rng.random() < 0.2 else name
        return str(rng.randint(low, high))

    def item() -> str:
        roll = rng.random()
        if roll < 0.30:
            return value()
        if roll < 0.45:
            return f"{value()}-{value()}"
        if roll < 0.55:
            return f"{value()}/{rng.randint(1, high - low + 1) if rng.random() < 0.9 else 0}"
        if roll < 0.62:
            return f"*/{rng.randint(1, high - low + 1) if rng.random() < 0.9 else 0}"
        if roll < 0.70:
            return f"{value()}-{value()}/{rng.randint(1, 9)}"
        if roll < 0.75:
            return "*"
        if extra and roll < 0.95:
            return rng.choice(extra)()
        if roll < 0.97:
            return value()
        return rng.choice(GARBAGE)

    roll = rng.random()
    if roll < 0.2:
        return "*"
    if roll < 0.8:
        return item()
    return ",".join(item() for _ in range(rng.randint(2, 4)))


def fuzz_pattern(rng: random.Random, style: str) -> str:
    dow_low, dow_high = {"QUARTZ": (1, 7), "CRON4J": (0, 6)}.get(style, (0, 7))
    dom_extra = [lambda: "L", lambda: f"L-{rng.randint(0, 32)}", lambda: f"{rng.randint(0, 32)}W",
                 lambda: "LW", lambda: f"{rng.randint(1, 31)}L", lambda: "?"]
    dow_extra = [lambda: "L", lambda: f"{rng.randint(0, 8)}L",
                 lambda: f"{rng.randint(0, 8)}#{rng.randint(0, 7)}",
                 lambda: f"{rng.choice(DAY_NAMES)}#{rng.randint(1, 6)}",
                 lambda: f"{rng.choice(DAY_NAMES)}L", lambda: f"L-{rng.randint(0, 8)}", lambda: "?"]
    if style == "UNIX":  # no specials at all: a few, to see them refused
        dom_extra, dow_extra = dom_extra[:1] + dom_extra[-1:], dow_extra[2:3]
    elif style == "CRON4J":  # L in the day of month only
        dom_extra, dow_extra = dom_extra[:1] * 4 + dom_extra[2:3], dow_extra[1:3]
    elif style == "SPRING":  # ? and #
        dom_extra = [dom_extra[-1]] * 4 + dom_extra[:1]
        dow_extra = [dow_extra[2], dow_extra[3], dow_extra[-1], dow_extra[2], dow_extra[1]]
    if rng.random() < 0.6:
        minute = fuzz_field(rng, 0, 59, [], [])
    else:
        minute = str(rng.randint(0, 59))
    fields = [
        minute,
        fuzz_field(rng, 0, 23, [], []),
        fuzz_field(rng, 1, 31, [], dom_extra),
        fuzz_field(rng, 1, 12, MONTH_NAMES, []),
        fuzz_field(rng, dow_low, dow_high, DAY_NAMES, dow_extra),
    ]
    if style in SIX_FIELDS:
        fields.insert(0, fuzz_field(rng, 0, 59, [], []) if rng.random() < 0.5 else str(rng.randint(0, 59)))
        day_of_month, day_of_week = 3, 5
    else:
        day_of_month, day_of_week = 2, 4
    if style == "QUARTZ":
        if rng.random() < 0.92:  # mostly well-formed: exactly one of the day fields is ?
            fields[rng.choice([day_of_month, day_of_week])] = "?"
        if rng.random() < 0.25:
            fields.append(rng.choice(["2026", "2026-2030", "*", "2027/2", "2026,2028", "2030-2026",
                                      "1969", "2100", "2027-2099/5", str(rng.randint(1965, 2105))]))
    elif style in SIX_FIELDS and rng.random() < 0.3:
        fields[rng.choice([day_of_month, day_of_week])] = "?"
    elif rng.random() < 0.6:  # a five-field pattern restricts one day field more often than not
        fields[rng.choice([day_of_month, day_of_week])] = "*"
    if rng.random() < 0.03:
        fields = fields[:-1] if rng.random() < 0.5 else [*fields, "0"]
    separator = rng.choice([" "] * 12 + ["  ", "\t", " \t "])
    pattern = separator.join(fields)
    if rng.random() < 0.03:
        pattern = rng.choice([" ", "  "]) + pattern + rng.choice(["", " ", "\t"])
    if rng.random() < 0.02:
        pattern = pattern + " || " + fuzz_pattern(rng, style)
    if style == "SPRING53" and rng.random() < 0.01:
        pattern = rng.choice(["@daily", "@hourly", "@weekly", "@monthly", "@yearly", "@annually",
                              "@midnight", "@reboot", "@DAILY", " @daily"])
    return pattern


def fuzz() -> list[Row]:
    rows = []
    for style in STYLES:
        rng = random.Random(f"20261206-{style}")
        patterns, seen = [], set()
        while len(patterns) < FUZZ_PATTERNS:
            pattern = fuzz_pattern(rng, style)
            if pattern not in seen and "\n" not in pattern:
                seen.add(pattern)
                patterns.append(pattern)
        rows += [(style, p, "UTC", s, FUZZ_COUNT) for p in patterns for s in FUZZ_STARTS]
    return rows


SUITES = {"catalogue": catalogue, "zones": zones, "clocks": clocks, "sweeps": sweeps,
          "calendar": calendar_suite, "fuzz": fuzz}


def build(name: str) -> list[str]:
    rows = SUITES[name]()
    lines = []
    for (style, pattern, zone, start, count), answer in zip(rows, run_oracle(rows), strict=True):
        lines.append(json.dumps({"style": style, "pattern": pattern, "zone": zone,
                                 "start": start, "count": count, **answer},
                                sort_keys=True, separators=(",", ":")))
    return lines


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true", help="compare, do not write")
    parser.add_argument("suites", nargs="*", default=list(SUITES))
    args = parser.parse_args()
    status = 0
    for name in args.suites:
        lines = build(name)
        target = CASES / f"{name}.jsonl.gz"
        content = ("\n".join(lines) + "\n").encode()
        if args.check:
            current = gzip.decompress(target.read_bytes()) if target.exists() else b""
            same = current == content
            print(f"{name}: {len(lines)} cases, {'same' if same else 'DIFFERENT'}")
            status |= not same
        else:
            # mtime=0: the same cases give the same bytes, so git sees no change.
            target.write_bytes(gzip.compress(content, mtime=0))
            size = target.stat().st_size
            print(f"{name}: {len(lines)} cases, {size // 1024} KiB -> "
                  f"{target.relative_to(HERE.parent.parent)}")
    return status


if __name__ == "__main__":
    sys.exit(main())
