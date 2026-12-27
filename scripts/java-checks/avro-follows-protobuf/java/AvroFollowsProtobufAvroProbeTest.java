package io.ekbatan.events.streaming.debeziumsmt.avro;

import java.nio.ByteBuffer;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Base64;
import java.util.Map;
import org.apache.avro.Schema;
import org.apache.avro.generic.GenericData;
import org.apache.avro.generic.GenericRecord;
import org.apache.avro.message.BinaryMessageDecoder;
import org.apache.kafka.connect.data.SchemaBuilder;
import org.apache.kafka.connect.data.Struct;
import org.apache.kafka.connect.source.SourceRecord;
import org.junit.jupiter.api.Test;

/**
 * The Avro half of ekbatan-rs's twin check scripts/java-checks/avro-follows-protobuf: runs Java's
 * own OutboxToAvroTransform on each case's payload, with a one-field schema, and writes what the
 * message holds. Not a test of this repository; the script copies it into a throwaway copy of the
 * Java working tree, runs it, and compares the file with the Protobuf half's.
 */
class AvroFollowsProtobufAvroProbeTest {

    @Test
    void run_the_cases() throws Exception {
        var cases = Files.readAllLines(Path.of(System.getenv("AVRO_PROTOBUF_CASES")));
        var out = Path.of(System.getenv("AVRO_PROTOBUF_OUT")).resolve("avro.tsv");
        var envelopePath = System.getProperty("ekbatan.actionEventSchema");
        var envelope = new Schema.Parser().parse(Files.readString(Path.of(envelopePath)));
        var dir = Files.createTempDirectory("avro-follows-protobuf");
        var lines = new ArrayList<String>();
        for (var line : cases) {
            if (line.isBlank() || line.startsWith("#")) {
                continue;
            }
            var column = line.split("\t", -1);
            var id = column[0];
            var field = column[1];
            var avroField = column[2];
            var payload = column[4];
            if (avroField.equals("-")) {
                continue;
            }
            String outcome;
            try {
                var schemaText = "{\"type\":\"record\",\"name\":\"ProbeEvent\",\"namespace\":\"wallet.avro\","
                        + "\"fields\":[{\"name\":\"" + field + "\"," + avroField + "}]}";
                var schemaPath = dir.resolve("ProbeEvent-" + id + ".avsc");
                Files.writeString(schemaPath, schemaText);
                var transform = new OutboxToAvroTransform<SourceRecord>();
                transform.configure(Map.of(
                        OutboxToAvroTransform.ACTION_EVENT_SCHEMA_CONFIG, envelopePath,
                        OutboxToAvroTransform.SCHEMAS_CONFIG, "wallet.avro.ProbeEvent:" + schemaPath));
                var value = (byte[]) transform.apply(record(payload)).value();
                var event = new BinaryMessageDecoder<GenericRecord>(GenericData.get(), envelope).decode(value);
                var payloadBuffer = ((ByteBuffer) event.get("payload")).duplicate();
                var payloadBytes = new byte[payloadBuffer.remaining()];
                payloadBuffer.get(payloadBytes);
                var payloadSchema = new Schema.Parser().parse(schemaText);
                var decoded = new BinaryMessageDecoder<GenericRecord>(GenericData.get(), payloadSchema)
                        .decode(payloadBytes);
                outcome = render(decoded.get(field)) + "\t";
            } catch (Exception e) {
                outcome = "refused\t" + reason(e);
            }
            lines.add(id + "\t" + outcome);
        }
        Files.write(out, lines);
    }

    static String render(Object value) {
        if (value == null) {
            return "null";
        }
        if (value instanceof CharSequence text) {
            return "text:" + oneLine(text.toString());
        }
        if (value instanceof Double number) {
            return "double:" + number;
        }
        if (value instanceof Float number) {
            return "float:" + number;
        }
        if (value instanceof Integer number) {
            return "int:" + number;
        }
        if (value instanceof Long number) {
            return "long:" + number;
        }
        if (value instanceof Boolean bool) {
            return "bool:" + bool;
        }
        if (value instanceof ByteBuffer buffer) {
            var copy = buffer.duplicate();
            var bytes = new byte[copy.remaining()];
            copy.get(bytes);
            return "bytes:" + Base64.getEncoder().encodeToString(bytes);
        }
        if (value instanceof GenericData.EnumSymbol symbol) {
            return "enum:" + symbol;
        }
        return "other:" + oneLine(String.valueOf(value));
    }

    static String reason(Throwable e) {
        var text = new StringBuilder(String.valueOf(e.getMessage()));
        for (var cause = e.getCause(); cause != null; cause = cause.getCause()) {
            text.append(" <- ").append(cause.getMessage());
        }
        var line = oneLine(text.toString());
        return line.length() <= 240 ? line : line.substring(0, 240) + "...";
    }

    static String oneLine(String text) {
        return text.replace("\\", "\\\\").replace("\t", "\\t").replace("\n", "\\n");
    }

    /** A row as Debezium's PostgreSQL connector sends it: micro timestamps, the JSON as text. */
    static SourceRecord record(String payload) {
        var micros = new SchemaBuilder(org.apache.kafka.connect.data.Schema.Type.INT64)
                .name("io.debezium.time.MicroTimestamp")
                .build();
        var text = org.apache.kafka.connect.data.Schema.STRING_SCHEMA;
        var optionalText = org.apache.kafka.connect.data.Schema.OPTIONAL_STRING_SCHEMA;
        var schema = SchemaBuilder.struct()
                .name("eventlog.events.Value")
                .field("id", text)
                .field("namespace", text)
                .field("action_id", text)
                .field("action_name", text)
                .field("action_params", text)
                .field("started_date", micros)
                .field("completion_date", micros)
                .field("model_id", optionalText)
                .field("model_type", optionalText)
                .field("event_type", optionalText)
                .field("payload", optionalText)
                .field("event_date", micros)
                .field("delivered", org.apache.kafka.connect.data.Schema.BOOLEAN_SCHEMA)
                .build();
        var row = new Struct(schema)
                .put("id", "0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a7b")
                .put("namespace", "wallet")
                .put("action_id", "0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a7c")
                .put("action_name", "ProbeAction")
                .put("action_params", "{}")
                .put("started_date", 1_785_492_930_123_456L)
                .put("completion_date", 1_785_492_931_654_321L)
                .put("model_id", "wallet-1")
                .put("model_type", "Wallet")
                .put("event_type", "ProbeEvent")
                .put("payload", payload)
                .put("event_date", 1_785_492_931_500_000L)
                .put("delivered", false);
        var envelopeSchema = SchemaBuilder.struct()
                .name("debezium.Envelope")
                .field("after", schema)
                .field("op", org.apache.kafka.connect.data.Schema.STRING_SCHEMA)
                .build();
        return new SourceRecord(
                Map.of(),
                Map.of(),
                "topic",
                envelopeSchema,
                new Struct(envelopeSchema).put("after", row).put("op", "c"));
    }
}
