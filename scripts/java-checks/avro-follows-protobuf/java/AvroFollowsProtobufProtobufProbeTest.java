package io.ekbatan.events.streaming.debeziumsmt.protobuf;

import com.google.protobuf.ByteString;
import com.google.protobuf.DescriptorProtos.DescriptorProto;
import com.google.protobuf.DescriptorProtos.EnumDescriptorProto;
import com.google.protobuf.DescriptorProtos.EnumValueDescriptorProto;
import com.google.protobuf.DescriptorProtos.FieldDescriptorProto;
import com.google.protobuf.DescriptorProtos.FileDescriptorProto;
import com.google.protobuf.DescriptorProtos.FileDescriptorSet;
import com.google.protobuf.DescriptorProtos.OneofDescriptorProto;
import com.google.protobuf.Descriptors.Descriptor;
import com.google.protobuf.Descriptors.EnumValueDescriptor;
import com.google.protobuf.DynamicMessage;
import com.google.protobuf.Message;
import com.google.protobuf.TimestampProto;
import com.google.protobuf.WrappersProto;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Base64;
import java.util.Map;
import org.apache.kafka.connect.data.SchemaBuilder;
import org.apache.kafka.connect.data.Struct;
import org.apache.kafka.connect.source.SourceRecord;
import org.junit.jupiter.api.Test;

/**
 * The Protobuf half of ekbatan-rs's twin check scripts/java-checks/avro-follows-protobuf: runs
 * Java's own OutboxToProtobufTransform on each case's payload, with a one-field message, and writes
 * what the message holds. Not a test of this repository; the script copies it into a throwaway copy
 * of the Java working tree, runs it, and compares the file with the Avro half's.
 */
class AvroFollowsProtobufProtobufProbeTest {

    @Test
    void run_the_cases() throws Exception {
        var cases = Files.readAllLines(Path.of(System.getenv("AVRO_PROTOBUF_CASES")));
        var out = Path.of(System.getenv("AVRO_PROTOBUF_OUT")).resolve("protobuf.tsv");
        var envelopePath = System.getProperty("ekbatan.actionEventDescriptor");
        Descriptor envelope = null;
        try (var in = Files.newInputStream(Path.of(envelopePath))) {
            for (var file : OutboxToProtobufTransform.buildFileDescriptors(FileDescriptorSet.parseFrom(in))) {
                var found = file.findMessageTypeByName("ActionEvent");
                if (found != null) {
                    envelope = found;
                }
            }
        }
        var dir = Files.createTempDirectory("avro-follows-protobuf");
        var lines = new ArrayList<String>();
        for (var line : cases) {
            if (line.isBlank() || line.startsWith("#")) {
                continue;
            }
            var column = line.split("\t", -1);
            var id = column[0];
            var field = column[1];
            var protoType = column[3];
            var payload = column[4];
            if (protoType.equals("-")) {
                continue;
            }
            String outcome;
            try {
                var set = descriptorSet(field, protoType);
                var descriptorPath = dir.resolve("probe-" + id + ".desc");
                try (var output = Files.newOutputStream(descriptorPath)) {
                    set.writeTo(output);
                }
                var payloadType = OutboxToProtobufTransform.buildFileDescriptors(set).stream()
                        .filter(file -> file.getName().equals("probe.proto"))
                        .findFirst()
                        .orElseThrow()
                        .findMessageTypeByName("ProbeEvent");
                var transform = new OutboxToProtobufTransform<SourceRecord>();
                transform.configure(Map.of(
                        OutboxToProtobufTransform.ACTION_EVENT_DESCRIPTOR_CONFIG, envelopePath,
                        OutboxToProtobufTransform.PAYLOAD_DESCRIPTORS_CONFIG,
                        "wallet.proto.ProbeEvent:" + descriptorPath));
                var value = (byte[]) transform.apply(record(payload)).value();
                var event = DynamicMessage.parseFrom(envelope, value);
                var payloadBytes = (ByteString) event.getField(envelope.findFieldByName("payload"));
                var decoded = DynamicMessage.parseFrom(payloadType, payloadBytes);
                var fieldDescriptor = payloadType.findFieldByName(field);
                if (fieldDescriptor.hasPresence() && !decoded.hasField(fieldDescriptor)) {
                    outcome = "null\t";
                } else {
                    outcome = render(decoded.getField(fieldDescriptor)) + "\t";
                }
            } catch (Exception e) {
                outcome = "refused\t" + reason(e);
            }
            lines.add(id + "\t" + outcome);
        }
        Files.write(out, lines);
    }

    /** A proto3 file, package wallet.proto, with one message ProbeEvent holding the one field. */
    static FileDescriptorSet descriptorSet(String field, String protoType) {
        var set = FileDescriptorSet.newBuilder();
        var file = FileDescriptorProto.newBuilder()
                .setName("probe.proto")
                .setPackage("wallet.proto")
                .setSyntax("proto3");
        var message = DescriptorProto.newBuilder().setName("ProbeEvent");
        var builder = FieldDescriptorProto.newBuilder()
                .setName(field)
                .setNumber(1)
                .setLabel(FieldDescriptorProto.Label.LABEL_OPTIONAL);
        var type = protoType;
        if (type.startsWith("optional ")) {
            type = type.substring("optional ".length());
            builder.setProto3Optional(true).setOneofIndex(0);
            message.addOneofDecl(OneofDescriptorProto.newBuilder().setName("_" + field));
        }
        switch (type) {
            case "string" -> builder.setType(FieldDescriptorProto.Type.TYPE_STRING);
            case "double" -> builder.setType(FieldDescriptorProto.Type.TYPE_DOUBLE);
            case "float" -> builder.setType(FieldDescriptorProto.Type.TYPE_FLOAT);
            case "int32" -> builder.setType(FieldDescriptorProto.Type.TYPE_INT32);
            case "int64" -> builder.setType(FieldDescriptorProto.Type.TYPE_INT64);
            case "bool" -> builder.setType(FieldDescriptorProto.Type.TYPE_BOOL);
            case "bytes" -> builder.setType(FieldDescriptorProto.Type.TYPE_BYTES);
            case "enum" -> {
                builder.setType(FieldDescriptorProto.Type.TYPE_ENUM).setTypeName(".wallet.proto.Colour");
                file.addEnumType(EnumDescriptorProto.newBuilder()
                        .setName("Colour")
                        .addValue(EnumValueDescriptorProto.newBuilder()
                                .setName("RED")
                                .setNumber(0))
                        .addValue(EnumValueDescriptorProto.newBuilder()
                                .setName("GREEN")
                                .setNumber(1)));
            }
            case "DoubleValue", "StringValue", "Int64Value" -> {
                builder.setType(FieldDescriptorProto.Type.TYPE_MESSAGE).setTypeName(".google.protobuf." + type);
                file.addDependency("google/protobuf/wrappers.proto");
                set.addFile(WrappersProto.getDescriptor().toProto());
            }
            case "Timestamp" -> {
                builder.setType(FieldDescriptorProto.Type.TYPE_MESSAGE).setTypeName(".google.protobuf.Timestamp");
                file.addDependency("google/protobuf/timestamp.proto");
                set.addFile(TimestampProto.getDescriptor().toProto());
            }
            default -> throw new IllegalArgumentException("unknown proto type in cases.tsv: " + protoType);
        }
        message.addField(builder);
        file.addMessageType(message);
        return set.addFile(file).build();
    }

    static String render(Object value) {
        if (value instanceof String text) {
            return "text:" + oneLine(text);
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
        if (value instanceof ByteString bytes) {
            return "bytes:" + Base64.getEncoder().encodeToString(bytes.toByteArray());
        }
        if (value instanceof EnumValueDescriptor symbol) {
            return "enum:" + symbol.getName();
        }
        if (value instanceof Message message) {
            var type = message.getDescriptorForType();
            if (type.getFullName().equals("google.protobuf.Timestamp")) {
                var seconds = (Long) message.getField(type.findFieldByName("seconds"));
                var nanos = (Integer) message.getField(type.findFieldByName("nanos"));
                // As epoch microseconds, so it compares with an Avro timestamp-micros long.
                return "long:" + (seconds * 1_000_000L + nanos / 1_000);
            }
            var inner = type.findFieldByName("value");
            if (inner != null) {
                return render(message.getField(inner));
            }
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
