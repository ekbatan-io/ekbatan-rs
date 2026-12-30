# Event fields: whose job is each problem? (ledger)

The user's request (2026-12-30): go through every item the "Event fields end to end" page marks
yellow, red or hatched, and decide, very thoroughly, whether fixing it is the framework's job, the
app's (the user's), or both; fix what the framework should fix; leave alone what only the app
should handle; then update the page.

Each row is settled by a run, never by reading alone. Judgement calls go to
`DECISIONS-TO-REVIEW.md`. Commits: Rust and Python on main, no push; Java stays uncommitted (the
user is not ready to commit Java).

## The rule

- **Framework**: the app did the normal, documented thing and Ekbatan's own code (or a type or
  setting Ekbatan picked for it) still loses, changes or refuses the value. Fixed in code.
- **App**: the app's own choice causes it (a schema type, a name, a format, its own serde type)
  and a right choice exists. The framework's part is at most a docs line, so the right choice is
  easy to find.
- **Both**: a limit of the language or the format that no code can remove. The framework
  documents it, keeps its own behaviour consistent and gives the way out; the app decides whether
  it matters to it.

## The items (31 on the page, 16 problems)

| # | Page ids | Problem | Whose | Fix | Status |
|---|---|---|---|---|---|
| 1 | `whole-number/kafka/json/rust` | No Rust number type past `i128`'s 38 digits; num-bigint's own serde writes `[1,[...]]` and refuses Java's number | Both: Rust has no built-in type (language); Ekbatan's macro wrote num-bigint's own shape | `ekbatan::json::big_number`, put on `BigInt`/`BigUint`/`BigDecimal` by the macros; the app picks the crate | Done, EKB-0284/0285 |
| 2 | `decimal/kafka/json/rust` | Ekbatan's `number` module read a `Decimal` with `from_str`, which rounds past 28 digits without a word | Framework (Ekbatan's code changed the value) | Refused instead; zeros at the end past the 28th place dropped (no number changes) | Done, EKB-0284/0285 |
| 3 | `decimal/writer/rust-decimal` | The app's own `Decimal::from_str` rounds before Ekbatan sees the value | App (its type and its call), with a framework way out | `BigDecimal` + `big_number` documented as the way to every digit | Done, EKB-0285 |
| 4 | `whole-number/kafka/avro-bytes-decimal-p-0/rust`, `decimal/kafka/avro-bytes-decimal-p-s/rust`, `moment-utc/kafka/avro-long-timestamp-micros/rust`, `date/kafka/avro-int-date/rust`, `bytes/kafka/avro-bytes/rust` | Rust's Avro reader handed over apache-avro's values: `from_value` refuses `Decimal`, `DateTime<Utc>`, `NaiveDate`, `Vec<u8>` (loud), and gives a decimal only as unscaled bytes; the scale lives in the schema | Framework: its documented path didn't work for the types its own table names, and a decimal could only be read by scaling it by hand | `avro::record_to_json`: the payload in the JSON stream's shapes, read with `tree_to_value` into natural types | Done, EKB-0286/0287 |
| 5 | `list-or-object/writer/rust-vec-struct` | A struct nested in an event keeps serde's own names and shapes; Java and Python read its two-word fields as null (run) | App (its own serde type); docs already said what to add | Docs now also say what happens without it | Done (docs), EKB-0288 |
| 6 | `enum/kafka/protobuf-enum` | Java's Protobuf transform turned an enum name the `.proto` lacks into the first value (`ignoringUnknownFields` also skips unknown enum names); Avro refuses | Framework (Ekbatan's parser setting changed the value) | The transform refuses every enum value protobuf would drop (an unknown or wrong-case name, a number a proto2 enum lacks, `true`, `1.5`, null in a list or map of enums), naming the field, never the value | Done in Java, uncommitted: 90 module tests; the Avro-follows-Protobuf twin check gives 92 cases, 0 off (S.18 now the same, S.39-S.41 new) |
| 7 | `moment-utc/kafka/json/python`, `local-date-time/kafka/json/python`, `time-of-day/kafka/json/python`, `duration/kafka/json/python` | Python's times stop at microseconds | Both: a language limit; Ekbatan cuts the rest the way Python's own `fromisoformat` does (run), for all four kinds alike; already documented | None in code | Settled |
| 8 | `decimal/kafka/protobuf-double` (+3 cells) | A decimal in a Protobuf `double` keeps about 17 digits | App (schema choice); docs say to use `string` | None | Settled |
| 9 | `moment-utc/kafka/avro-long-timestamp-micros` | Avro `timestamp-micros` drops nanoseconds | App (schema choice; `timestamp-nanos` exists and the transform fills it); Ekbatan's own clocks are whole microseconds in Java and Rust | The types pages of all 3 ports now name `timestamp-nanos` | Done (docs) |
| 10 | `offset-time/writer/java-zoneddatetime`, `offset-time/writer/python-offsetdatetime-zoneinfo` | A zone name is not written, only the offset | App (decided as docs by the user, open item 26) | None | Settled |
| 11 | `offset-time/kafka/json/java` | Java's Jackson moves a time with an offset to UTC when reading | App (its mapper's setting; open item 5, docs) | None | Settled |
| 12 | `enum/writer/rust-enum` | serde writes a Rust variant as spelled: `Red`, where Java expects `RED` | App (its type's naming; docs give the attribute); every reader refuses it, and Protobuf will too after item 6 | Docs say who refuses it | Done (docs), EKB-0288 |
| 13 | `list-or-object/kafka/protobuf-repeated-message` | Protobuf can't tell an empty list from a missing one | Both: the format's rule; documented | None | Settled |
| 14 | `no-value/kafka/avro-t-alone` (+3 cells) | An Avro field with no null branch: the transform refuses the event | App (schema choice); the refusal names the field and the fix | None | Settled |
| 15 | `no-value/kafka/protobuf-t-alone` (+3 cells) | A plain Protobuf field turns null into 0 or empty text | App (schema choice; decided as docs by the user, open item 29) | None | Settled |
| 16 | `whole-number` texts | The page said "any size" where Python stops at 4,300 digits and the Avro transform (Jackson) at 1,000 characters | Page | Page text; Python's writer refuses one too (run), and the Python and Java docs now say 4,300 | Done |

## Notes per item

- **1, 2, 3.** Ekbatan depends on no big-number crate: `big_number` is generic over a type that
  prints and reads itself as a number (`Display` + `FromStr`), so `BigInt`, `BigUint`,
  `BigDecimal` and a `U256` of the app's own all work. The macros map the three names, as they
  map `Decimal` by name. A `BigInt` refuses `1.5` (its own `FromStr`), where Jackson's
  `BigInteger` cuts it to 1: logged in DECISIONS-TO-REVIEW. The writer now gives every number
  with an exponent Java's `BigDecimal.toString()` form (serde_json lowercases the `E`; checked
  against Java 25's own answers). The Jackson twin test showed exactly the 4 expected cases move
  from "rounded" to "refused" (4 of 4,082).
- **4.** `from_value` never changed a value without a word: every natural type is refused
  loudly, and only `apache_avro::Decimal` reads, as the raw unscaled number (run). The fix gives
  parity with Python (fastavro converts logical types) and Java (generated classes), and one
  payload type for both streams.
- **5, 12.** Jackson 3.1.8's `FAIL_ON_UNKNOWN_PROPERTIES` is off by default: a snake_case key is
  skipped and the camelCase field reads as null; Python's `decode` does the same, following
  Jackson (run). A helper attribute for nested types (camelCase and the marks in one line) was
  considered and not built: it would be a new public macro for the app's own types, which serde's
  own attributes already cover. Offered in the report instead.
- **6.** Protobuf-java's own source has a todo asking whether `ignoringUnknownFields` should
  still refuse a non-numeric enum value. Numbers stay accepted (protobuf keeps an unknown number
  as such: nothing is changed).
- **7.** Python 3.14's `datetime.fromisoformat("...T10:00:00.9999999")` gives `.999999`: the same
  cut. Refusing instead would make every event with nanoseconds from Java or Rust unreadable in
  Python, for a loss under a microsecond.

## Seen along the way, not part of the page

- A Rust consumer that marks a field `ekbatan::json::duration` (or `number`, `big_number`) must
  depend on the whole `ekbatan` crate, Diesel and all; `ekbatan-action-event` doesn't re-export
  `ekbatan::json`. Left as it is.
- Python's `decode` puts the value it refuses in its error (`cannot read 'Green' ...`), where Rust
  and Java never repeat a payload value. Left as it is.
- Java's Avro transform does repeat a value in two timestamp errors (`Field 'x' is '<value>',
  which does not fit ...` and `'<value>' is not ISO-8601`), where its other errors and the
  Protobuf transform's never do. Left as it is: not part of the page, and Java is the user's.
- Python's 4,300-digit refusal comes from the JSON parser, so its error doesn't name the field.
  Left as it is: it is loud, and names the way out (`sys.set_int_max_str_digits`).

## The page after this work

14 boxes were hatched. 8 of them were Ekbatan's and are fixed (items 1, 2, 4, 6). The other 6
turned out not to be Ekbatan's: items 3 and 5 are the app's choice, and item 7 is Python's own
limit. So nothing is hatched any more. The 24 marks left each say whose they are: `the app's
choice` (19), `language limit` (4: Python's microseconds), `format limit` (1: Protobuf's empty
list).
