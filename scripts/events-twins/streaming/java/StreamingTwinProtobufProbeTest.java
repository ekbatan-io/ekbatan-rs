package io.ekbatan.events.streaming.debeziumsmt.protobuf;

import com.google.protobuf.DescriptorProtos.DescriptorProto;
import com.google.protobuf.DescriptorProtos.FieldDescriptorProto;
import com.google.protobuf.DescriptorProtos.FileDescriptorProto;
import com.google.protobuf.DescriptorProtos.FileDescriptorSet;
import com.google.protobuf.DescriptorProtos.OneofDescriptorProto;
import com.google.protobuf.Descriptors.FileDescriptor;
import com.google.protobuf.DynamicMessage;
import com.google.protobuf.TimestampProto;
import com.google.protobuf.UnknownFieldSet;
import com.google.protobuf.Value;
import com.google.protobuf.util.JsonFormat;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Duration;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import org.apache.kafka.connect.data.Schema;
import org.apache.kafka.connect.data.SchemaBuilder;
import org.apache.kafka.connect.data.Struct;
import org.apache.kafka.connect.source.SourceRecord;
import org.junit.jupiter.api.Test;

/**
 * A twin probe for ekbatan-rs, not a test of this repository: Java's OutboxToProtobufTransform
 * encodes the outbox rows the Rust port wrote (rows.<db>.jsonl in $STREAMING_TWINS_DIR, as
 * Debezium's JSON converter carries them), and keeps what it wrote: protobuf.<db>.<n>.bin, and one
 * line per row in java.protobuf.<db>.out; for a StreamingProbeEvent the line adds what a Java
 * consumer reads back from the message: each duration's text through Duration.parse, as
 * seconds,nanos; for a MeasuredProbeEvent, each double and float as Java prints it. The payload descriptors are wallet.streaming.proto of
 * ekbatan-rs's wallet-example/tests/fixtures/streaming-twins/schemas, built here as protoc would
 * with --include_imports. Copied into this module by ekbatan-rs's
 * scripts/events-twins/streaming/run.sh, in a throwaway clone.
 */
class StreamingTwinProtobufProbeTest {

    @Test
    void encode_the_rows_rust_wrote() throws Exception {
        var dir = Path.of(System.getenv("STREAMING_TWINS_DIR"));
        var descriptors = dir.resolve("wallet.streaming.desc");
        try (var stream = Files.newOutputStream(descriptors)) {
            FileDescriptorSet.newBuilder()
                    .addFile(TimestampProto.getDescriptor().toProto())
                    .addFile(payloadFile())
                    .build()
                    .writeTo(stream);
        }
        var transform = new OutboxToProtobufTransform<SourceRecord>();
        transform.configure(Map.of(
                OutboxToProtobufTransform.ACTION_EVENT_DESCRIPTOR_CONFIG,
                System.getProperty("ekbatan.actionEventDescriptor"),
                OutboxToProtobufTransform.PAYLOAD_DESCRIPTORS_CONFIG,
                "wallet.streaming.proto.StreamingProbeEvent:" + descriptors
                        + ",wallet.streaming.proto.WalletCreatedEvent:" + descriptors
                        + ",wallet.streaming.proto.MeasuredProbeEvent:" + descriptors));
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
                    var encoded = transform.apply(record(db, parse(line)));
                    if (encoded == null) {
                        answer = "SKIPPED";
                    } else {
                        var bytes = (byte[]) encoded.value();
                        Files.write(dir.resolve("protobuf." + db + "." + n + ".bin"), bytes);
                        answer = "WRITTEN" + readBack(bytes);
                    }
                } catch (RuntimeException e) {
                    answer = "ERR " + e.getClass().getSimpleName() + ": " + e.getMessage();
                }
                answers.add(n + "\t" + answer);
                n++;
            }
            Files.write(dir.resolve("java.protobuf." + db + ".out"), answers);
        }
    }

    /**
     * A Java consumer's read of the message: the durations of a StreamingProbeEvent. The envelope's
     * event_type is its field 10 and payload its field 11 (ActionEvent.proto).
     */
    static String readBack(byte[] bytes) throws Exception {
        var envelope = UnknownFieldSet.parseFrom(bytes);
        var type = envelope.getField(10).getLengthDelimitedList();
        var file = FileDescriptor.buildFrom(payloadFile(), new FileDescriptor[] {TimestampProto.getDescriptor()});
        if (!type.isEmpty() && type.get(0).toStringUtf8().equals("MeasuredProbeEvent")) {
            var descriptor = file.findMessageTypeByName("MeasuredProbeEvent");
            var payload =
                    DynamicMessage.parseFrom(descriptor, envelope.getField(11).getLengthDelimitedList().get(0));
            var maybe = descriptor.findFieldByName("maybe");
            return "\tread ratio=" + payload.getField(descriptor.findFieldByName("ratio")) + " peak="
                    + payload.getField(descriptor.findFieldByName("peak")) + " low="
                    + payload.getField(descriptor.findFieldByName("low")) + " maybe="
                    + (payload.hasField(maybe) ? payload.getField(maybe) : null);
        }
        if (type.isEmpty() || !type.get(0).toStringUtf8().equals("StreamingProbeEvent")) {
            return "";
        }
        var descriptor = file.findMessageTypeByName("StreamingProbeEvent");
        var payload = DynamicMessage.parseFrom(descriptor, envelope.getField(11).getLengthDelimitedList().get(0));
        var wait = descriptor.findFieldByName("wait");
        var pause = descriptor.findFieldByName("pause");
        return "\tread wait=" + duration(payload.getField(wait))
                + " pause=" + duration(payload.hasField(pause) ? payload.getField(pause) : null);
    }

    static String duration(Object text) {
        if (text == null) {
            return "null";
        }
        var d = Duration.parse(text.toString());
        return d.getSeconds() + "," + d.getNano();
    }

    /** wallet.streaming.proto, as protoc compiles it. */
    static FileDescriptorProto payloadFile() {
        var probe = DescriptorProto.newBuilder()
                .setName("StreamingProbeEvent")
                .addField(field("model_id", 1, FieldDescriptorProto.Type.TYPE_STRING))
                .addField(field("model_name", 2, FieldDescriptorProto.Type.TYPE_STRING))
                .addField(field("raw", 3, FieldDescriptorProto.Type.TYPE_BYTES))
                .addField(field("amount", 4, FieldDescriptorProto.Type.TYPE_STRING))
                .addField(field("at", 5, FieldDescriptorProto.Type.TYPE_MESSAGE).toBuilder()
                        .setTypeName(".google.protobuf.Timestamp"))
                .addField(field("local_at", 6, FieldDescriptorProto.Type.TYPE_STRING))
                .addField(field("note", 7, FieldDescriptorProto.Type.TYPE_STRING).toBuilder()
                        .setProto3Optional(true)
                        .setOneofIndex(0))
                .addField(field("wait", 8, FieldDescriptorProto.Type.TYPE_STRING))
                .addField(field("pause", 9, FieldDescriptorProto.Type.TYPE_STRING).toBuilder()
                        .setProto3Optional(true)
                        .setOneofIndex(1))
                .addOneofDecl(OneofDescriptorProto.newBuilder().setName("_note"))
                .addOneofDecl(OneofDescriptorProto.newBuilder().setName("_pause"));
        var created = DescriptorProto.newBuilder()
                .setName("WalletCreatedEvent")
                .addField(field("model_id", 1, FieldDescriptorProto.Type.TYPE_STRING))
                .addField(field("model_name", 2, FieldDescriptorProto.Type.TYPE_STRING))
                .addField(field("owner_id", 3, FieldDescriptorProto.Type.TYPE_STRING))
                .addField(field("currency", 4, FieldDescriptorProto.Type.TYPE_STRING))
                .addField(field("initial_balance", 5, FieldDescriptorProto.Type.TYPE_STRING));
        var measured = DescriptorProto.newBuilder()
                .setName("MeasuredProbeEvent")
                .addField(field("model_id", 1, FieldDescriptorProto.Type.TYPE_STRING))
                .addField(field("model_name", 2, FieldDescriptorProto.Type.TYPE_STRING))
                .addField(field("label", 3, FieldDescriptorProto.Type.TYPE_STRING))
                .addField(field("ratio", 4, FieldDescriptorProto.Type.TYPE_DOUBLE))
                .addField(field("peak", 5, FieldDescriptorProto.Type.TYPE_FLOAT))
                .addField(field("low", 6, FieldDescriptorProto.Type.TYPE_DOUBLE))
                .addField(field("maybe", 7, FieldDescriptorProto.Type.TYPE_DOUBLE).toBuilder()
                        .setProto3Optional(true)
                        .setOneofIndex(0))
                .addOneofDecl(OneofDescriptorProto.newBuilder().setName("_maybe"));
        return FileDescriptorProto.newBuilder()
                .setName("wallet/streaming.proto")
                .setPackage("wallet.streaming.proto")
                .setSyntax("proto3")
                .addDependency("google/protobuf/timestamp.proto")
                .addMessageType(probe)
                .addMessageType(created)
                .addMessageType(measured)
                .build();
    }

    /** A field as protoc writes it, its JSON name the lowerCamel form of its name. */
    static FieldDescriptorProto field(String name, int number, FieldDescriptorProto.Type type) {
        var parts = name.split("_");
        var jsonName = new StringBuilder(parts[0]);
        for (var i = 1; i < parts.length; i++) {
            jsonName.append(Character.toUpperCase(parts[i].charAt(0))).append(parts[i].substring(1));
        }
        return FieldDescriptorProto.newBuilder()
                .setName(name)
                .setNumber(number)
                .setType(type)
                .setLabel(FieldDescriptorProto.Label.LABEL_OPTIONAL)
                .setJsonName(jsonName.toString())
                .build();
    }

    /** The row as Debezium's connector for the database hands it to the transform. */
    static SourceRecord record(String db, Map<String, Value> row) {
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
                .put("started_date", (long) row.get("started_date").getNumberValue())
                .put("completion_date", (long) row.get("completion_date").getNumberValue())
                .put("model_id", text(row, "model_id"))
                .put("model_type", text(row, "model_type"))
                .put("event_type", text(row, "event_type"))
                .put("payload", text(row, "payload"))
                .put("event_date", (long) row.get("event_date").getNumberValue())
                .put("delivered", pg ? (Object) row.get("delivered").getBoolValue() : (Object)
                        (short) row.get("delivered").getNumberValue());
        var envelopeSchema = SchemaBuilder.struct()
                .name("dbserver1.eventlog.events.Envelope")
                .field("after", schema)
                .field("op", Schema.STRING_SCHEMA)
                .build();
        var envelope = new Struct(envelopeSchema).put("after", value).put("op", "c");
        return new SourceRecord(Map.of(), Map.of(), "dbserver1.eventlog.events", envelopeSchema, envelope);
    }

    /**
     * A line of rows.<db>.jsonl, read with protobuf's own JSON parser (this module has no other).
     * Its numbers are doubles: exact for the microsecond times here, which are below 2^53.
     */
    static Map<String, Value> parse(String line) {
        try {
            var builder = com.google.protobuf.Struct.newBuilder();
            JsonFormat.parser().merge(line, builder);
            return builder.build().getFieldsMap();
        } catch (com.google.protobuf.InvalidProtocolBufferException e) {
            throw new IllegalArgumentException("not a row: " + e.getMessage(), e);
        }
    }

    static String text(Map<String, Value> row, String column) {
        var value = row.get(column);
        return value == null || value.hasNullValue() ? null : value.getStringValue();
    }
}
