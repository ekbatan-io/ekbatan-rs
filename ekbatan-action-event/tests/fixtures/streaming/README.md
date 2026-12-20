# Messages Java wrote

Every `.bin` here was written by Java, not by this crate: the tests read what Java's Kafka
Connect transforms put on Kafka, and what Java's generated readers make of 62 inputs.

Copied unchanged from ekbatan-py's `tests/fixtures/streaming/` (its commit 60d453d3, EKB-0581),
where its probes wrote them. The probes, and how to run them again, are in ekbatan-py's
`parity-probes/streaming/README.md`:

| folder | written by | what |
| --- | --- | --- |
| `avro/` | `ParityStreamingAvroProbeTest`: Java's `OutboxToAvroTransform` on two rows | `event.bin`, `no-model.bin`, the payload schema `TestEvent.avsc`, Java's envelope schema `ActionEvent.avsc` |
| `protobuf/` | `ParityStreamingProtobufProbeTest`: Java's `OutboxToProtobufTransform` on the same two rows | `event.bin`, `no-model.bin`, the payload descriptor set `TestEvent.desc`, the envelope's compiled descriptor set `ActionEvent.desc` |
| `robustness/avro/` | `ParityRobustnessAvroProbeTest`: Java's `ActionEvent.fromByteBuffer` and the payload's reader on 41 inputs | `cases/*.bin`, the schemas used, and `java.out`: Java's answer per input |
| `robustness/protobuf/` | `ParityRobustnessProtobufProbeTest`: Java's `ActionEvent.parseFrom` and the payload's on 21 inputs | `cases/*.bin`, `payload.desc`, and `java.out` |

A `java.out` line is `CASE<TAB>OK|ERR<TAB>detail`: on `OK`, what Java read, as JSON (times in
microseconds from the epoch, with `+Nns` for nanoseconds below a microsecond, and bytes in hex);
on `ERR`, Java's exception.

When Java's envelope schemas change, run ekbatan-py's probes again and copy their output here.
