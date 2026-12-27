# The awkward event, as Java's transforms wrote it

One outbox row holding the awkward event: a trailing zero, 18 and 50 decimals, 60 digits, an
exponent, a negative, a whole number past 64 bits, the largest 64-bit one, a double, and text with
Persian, an emoji, quotes, a backslash, a newline and a control character. `tests/exact_numbers.rs`
reads it back from all three formats; none of its values may change on the way to a consumer.

Copied unchanged from ekbatan-py's `tests/fixtures/streaming/exact-numbers/` (its commit 992734a0,
EKB-0635; `avro-text/` and `input/payload-text.json` from EKB-0659), where its probes wrote them.
The probes, and how to run them again, are in ekbatan-py's `parity-probes/exact-numbers/README.md`.

| folder | what |
| --- | --- |
| `input/` | the row's `payload` and `action_params`: the text Java, Python and this port write for the event |
| `avro/` | `awkward.bin`, Java's `OutboxToAvroTransform` on the row, and the payload schema `AwkwardEvent.avsc` (each decimal with a schema it fits exactly) |
| `avro-text/` | `awkward.bin`, Java's `OutboxToAvroTransform` on the row with `input/payload-text.json` (the event plus a decimal with 300 decimal places and NaN, Infinity and -Infinity doubles), and `AwkwardEvent.avsc`, each decimal a `string` field: each holds the number's own text, as a Protobuf `string` field does |
| `protobuf/` | `awkward.bin`, Java's `OutboxToProtobufTransform` on the row, and the payload descriptor set `AwkwardEvent.desc` (each decimal a `string` field) |

Java's working tree that wrote them reads a payload's numbers exactly; Ekbatan for Java 1.3.2's
Avro transform reads them as doubles, and its message would hold rounded values these tests refuse.
`avro-text/` was written on 2026-12-27 by a Java working tree whose Avro transform puts a number
into a `string` field as its text and takes NaN and Infinity in a `double`, as its Protobuf
transform does; 1.3.2's refuses that row.
