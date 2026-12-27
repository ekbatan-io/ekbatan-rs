package io.ekbatan.events.streaming.debeziumsmt.avro;

import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.ObjectMapper;
import java.nio.ByteBuffer;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Duration;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import org.apache.avro.generic.GenericData;
import org.apache.avro.generic.GenericRecord;
import org.apache.avro.message.BinaryMessageDecoder;
import org.apache.kafka.connect.data.Schema;
import org.apache.kafka.connect.data.SchemaBuilder;
import org.apache.kafka.connect.data.Struct;
import org.apache.kafka.connect.source.SourceRecord;
import org.junit.jupiter.api.Test;

/**
 * A twin probe for ekbatan-rs, not a test of this repository: Java's OutboxToAvroTransform encodes
 * the outbox rows the Rust port wrote (rows.<db>.jsonl in $STREAMING_TWINS_DIR, as Debezium's
 * JSON converter carries them), and keeps what it wrote: avro.<db>.<n>.bin, and one line per row
 * in java.avro.<db>.out. For a StreamingProbeEvent the line adds what a Java consumer reads back
 * from the message: each duration's text through Duration.parse, as seconds,nanos; for a
 * MeasuredProbeEvent, each double and float as Java prints it. Copied into this module by
 * ekbatan-rs's
 * scripts/events-twins/streaming/run.sh, in a throwaway clone.
 */
class StreamingTwinAvroProbeTest {

    static final ObjectMapper MAPPER = new ObjectMapper();

    @Test
    void encode_the_rows_rust_wrote() throws Exception {
        var dir = Path.of(System.getenv("STREAMING_TWINS_DIR"));
        var schemas = Path.of(System.getenv("STREAMING_TWINS_SCHEMAS"));
        var envelope = new org.apache.avro.Schema.Parser()
                .parse(Files.readString(Path.of(System.getProperty("ekbatan.actionEventSchema"))));
        var probe = new org.apache.avro.Schema.Parser()
                .parse(Files.readString(schemas.resolve("wallet.streaming.avro.StreamingProbeEvent.avsc")));
        var measured = new org.apache.avro.Schema.Parser()
                .parse(Files.readString(schemas.resolve("wallet.streaming.avro.MeasuredProbeEvent.avsc")));
        var transform = new OutboxToAvroTransform<SourceRecord>();
        transform.configure(Map.of(
                OutboxToAvroTransform.ACTION_EVENT_SCHEMA_CONFIG, System.getProperty("ekbatan.actionEventSchema"),
                OutboxToAvroTransform.SCHEMAS_CONFIG,
                binding(schemas, "StreamingProbeEvent") + "," + binding(schemas, "WalletCreatedEvent") + ","
                        + binding(schemas, "MeasuredProbeEvent")));
        for (var db : List.of("pg", "mysql", "mariadb")) {
            var rows = dir.resolve("rows." + db + ".jsonl");
            if (!Files.exists(rows)) {
                continue;
            }
            var answers = new ArrayList<String>();
            var n = 0;
            for (var line : Files.readAllLines(rows)) {
                String answer;
                try {
                    var encoded = transform.apply(record(db, MAPPER.readTree(line)));
                    if (encoded == null) {
                        answer = "SKIPPED";
                    } else {
                        var bytes = (byte[]) encoded.value();
                        Files.write(dir.resolve("avro." + db + "." + n + ".bin"), bytes);
                        answer = "WRITTEN" + readBack(bytes, envelope, probe, measured);
                    }
                } catch (RuntimeException e) {
                    answer = "ERR " + e.getClass().getSimpleName() + ": " + e.getMessage();
                }
                answers.add(n + "\t" + answer);
                n++;
            }
            Files.write(dir.resolve("java.avro." + db + ".out"), answers);
        }
    }

    /**
     * A Java consumer's read of the message: the durations of a StreamingProbeEvent, the numbers of a
     * MeasuredProbeEvent.
     */
    static String readBack(
            byte[] bytes, org.apache.avro.Schema envelope, org.apache.avro.Schema probe, org.apache.avro.Schema measured)
            throws Exception {
        var event = new BinaryMessageDecoder<GenericRecord>(GenericData.get(), envelope).decode(bytes);
        if ("MeasuredProbeEvent".equals(String.valueOf(event.get("event_type")))) {
            var payload = new BinaryMessageDecoder<GenericRecord>(GenericData.get(), measured)
                    .decode((ByteBuffer) event.get("payload"));
            return "\tread ratio=" + payload.get("ratio") + " peak=" + payload.get("peak") + " low="
                    + payload.get("low") + " maybe=" + payload.get("maybe");
        }
        if (!"StreamingProbeEvent".equals(String.valueOf(event.get("event_type")))) {
            return "";
        }
        var payload = new BinaryMessageDecoder<GenericRecord>(GenericData.get(), probe)
                .decode((ByteBuffer) event.get("payload"));
        return "\tread wait=" + duration(payload.get("wait")) + " pause=" + duration(payload.get("pause"));
    }

    static String duration(Object text) {
        if (text == null) {
            return "null";
        }
        var d = Duration.parse(text.toString());
        return d.getSeconds() + "," + d.getNano();
    }

    static String binding(Path schemas, String eventType) {
        var name = "wallet.streaming.avro." + eventType;
        return name + ":" + schemas.resolve(name + ".avsc");
    }

    /** The row as Debezium's connector for the database hands it to the transform. */
    static SourceRecord record(String db, JsonNode row) {
        var pg = db.equals("pg");
        var micros = SchemaBuilder.int64().name("io.debezium.time.MicroTimestamp").build();
        var json = SchemaBuilder.string().name("io.debezium.data.Json").build();
        var optionalJson = SchemaBuilder.string().name("io.debezium.data.Json").optional().build();
        var uuid = pg ? SchemaBuilder.string().name("io.debezium.data.Uuid").build() : Schema.STRING_SCHEMA;
        var schema = SchemaBuilder.struct()
                .name("dbserver1.eventlog.events.Value")
                .field("id", uuid)
                .field("namespace", Schema.STRING_SCHEMA)
                .field("action_id", uuid)
                .field("action_name", Schema.STRING_SCHEMA)
                .field("action_params", json)
                .field("started_date", micros)
                .field("completion_date", micros)
                .field("model_id", Schema.OPTIONAL_STRING_SCHEMA)
                .field("model_type", Schema.OPTIONAL_STRING_SCHEMA)
                .field("event_type", Schema.OPTIONAL_STRING_SCHEMA)
                .field("payload", optionalJson)
                .field("event_date", micros)
                // PostgreSQL's BOOLEAN is a boolean; MySQL's and MariaDB's TINYINT(1) an INT16.
                .field("delivered", pg ? Schema.BOOLEAN_SCHEMA : Schema.INT16_SCHEMA)
                .build();
        var value = new Struct(schema)
                .put("id", text(row, "id"))
                .put("namespace", text(row, "namespace"))
                .put("action_id", text(row, "action_id"))
                .put("action_name", text(row, "action_name"))
                .put("action_params", text(row, "action_params"))
                .put("started_date", row.get("started_date").asLong())
                .put("completion_date", row.get("completion_date").asLong())
                .put("model_id", text(row, "model_id"))
                .put("model_type", text(row, "model_type"))
                .put("event_type", text(row, "event_type"))
                .put("payload", text(row, "payload"))
                .put("event_date", row.get("event_date").asLong())
                .put("delivered", pg ? (Object) row.get("delivered").asBoolean() : (Object)
                        (short) row.get("delivered").asInt());
        var envelopeSchema = SchemaBuilder.struct()
                .name("dbserver1.eventlog.events.Envelope")
                .field("after", schema)
                .field("op", Schema.STRING_SCHEMA)
                .build();
        var envelope = new Struct(envelopeSchema).put("after", value).put("op", "c");
        return new SourceRecord(Map.of(), Map.of(), "dbserver1.eventlog.events", envelopeSchema, envelope);
    }

    static String text(JsonNode row, String column) {
        var value = row.get(column);
        return value == null || value.isNull() ? null : value.asText();
    }
}
