package io.ekbatan.core.floats_twins;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.Map;
import org.junit.jupiter.api.Test;
import tools.jackson.databind.DeserializationFeature;
import tools.jackson.databind.json.JsonMapper;

/**
 * A twin probe for ekbatan-rs, not a test of this repository: what Java Ekbatan writes for a double
 * or float in an event (NaN and the infinities above all), and what it reads back into one, valid
 * and invalid, so the Rust port can do the same. Copied into ekbatan-core's tests by ekbatan-rs's
 * scripts/floats-twins/run.sh, in a throwaway clone. It writes java.floats.txt in
 * $FLOATS_TWINS_OUT:
 *
 * <ul>
 *   <li>{@code write<TAB>kind<TAB>case<TAB>text}: the JSON an event's field of that kind
 *       ({@code double}, {@code Double}, {@code float}, {@code Float}) is saved as: the app's mapper
 *       turns the event into a tree ({@code valueToTree}), and the JSON column's mapper writes the
 *       tree, as Ekbatan's event writer does;
 *   <li>{@code bits<TAB>kind<TAB>hex<TAB>text}: the same for 4,000 finite values given by their bits
 *       (a {@code double}'s or a {@code float}'s), random across every exponent and at the bottom
 *       of the subnormal range;
 *   <li>{@code read<TAB>input<TAB>double<TAB>Double<TAB>float<TAB>Float}: a JSON value read into a
 *       field of each kind the way Ekbatan's handler and Kafka JSON reader read an event (the JSON
 *       column's mapper reads the tree, then the app's mapper {@code treeToValue}): the value as
 *       Java prints it, {@code NULL}, or {@code REFUSED} and the exception's class;
 *   <li>{@code rust<TAB>kind<TAB>case<TAB>text<TAB>read}: the text the Rust port wrote
 *       ($FLOATS_TWINS_RUST, when given), and what Java reads from it into that kind.
 * </ul>
 */
class FloatsTwinProbeTest {

    /** The app's own mapper: Jackson's defaults. */
    static final JsonMapper APP = JsonMapper.builder().build();

    /** The mapper Ekbatan's JSON columns read and write with. */
    static final JsonMapper EXACT = JsonMapper.builder()
            .enable(DeserializationFeature.USE_BIG_DECIMAL_FOR_FLOATS)
            .build();

    public static class PrimitiveDouble {
        public double value;
    }

    public static class BoxedDouble {
        public Double value;
    }

    public static class PrimitiveFloat {
        public float value;
    }

    public static class BoxedFloat {
        public Float value;
    }

    @Test
    void probe() throws Exception {
        var out = Path.of(System.getenv("FLOATS_TWINS_OUT"));
        var lines = new ArrayList<String>();
        for (var c : doubles().entrySet()) {
            var primitive = new PrimitiveDouble();
            primitive.value = c.getValue();
            lines.add("write\tdouble\t" + c.getKey() + "\t" + written(primitive));
            var boxed = new BoxedDouble();
            boxed.value = c.getValue();
            lines.add("write\tDouble\t" + c.getKey() + "\t" + written(boxed));
        }
        lines.add("write\tDouble\tnull\t" + written(new BoxedDouble()));
        for (var c : floats().entrySet()) {
            var primitive = new PrimitiveFloat();
            primitive.value = c.getValue();
            lines.add("write\tfloat\t" + c.getKey() + "\t" + written(primitive));
            var boxed = new BoxedFloat();
            boxed.value = c.getValue();
            lines.add("write\tFloat\t" + c.getKey() + "\t" + written(boxed));
        }
        lines.add("write\tFloat\tnull\t" + written(new BoxedFloat()));

        // Many more finite values, by their bits: across every exponent, and at the bottom of
        // the subnormal range, where Java's at-least-two-digits rule shows.
        var random = new java.util.Random(4242);
        for (var i = 0; i < 2500; i++) {
            var bits = i < 500 ? random.nextLong() & 0x000f_ffff_ffff_ffffL : random.nextLong();
            if (i < 20) {
                bits = i;
            }
            var value = Double.longBitsToDouble(bits);
            if (!Double.isFinite(value)) {
                continue;
            }
            var holder = new PrimitiveDouble();
            holder.value = value;
            lines.add("bits\tdouble\t" + Long.toHexString(bits) + "\t" + written(holder));
        }
        for (var i = 0; i < 1500; i++) {
            var bits = i < 300 ? random.nextInt() & 0x007f_ffff : random.nextInt();
            if (i < 20) {
                bits = i;
            }
            var value = Float.intBitsToFloat(bits);
            if (!Float.isFinite(value)) {
                continue;
            }
            var holder = new PrimitiveFloat();
            holder.value = value;
            lines.add("bits\tfloat\t" + Integer.toHexString(bits) + "\t" + written(holder));
        }

        for (var input : Files.readAllLines(Path.of(System.getenv("FLOATS_TWINS_INPUTS")))) {
            if (input.isEmpty()) {
                continue;
            }
            lines.add("read\t" + input + "\t" + read(input, PrimitiveDouble.class) + "\t"
                    + read(input, BoxedDouble.class) + "\t" + read(input, PrimitiveFloat.class) + "\t"
                    + read(input, BoxedFloat.class));
        }

        var rust = System.getenv("FLOATS_TWINS_RUST");
        if (rust != null && !rust.isEmpty()) {
            for (var line : Files.readAllLines(Path.of(rust))) {
                var parts = line.split("\t", -1);
                var kind =
                        switch (parts[0]) {
                            case "double" -> PrimitiveDouble.class;
                            case "Double" -> BoxedDouble.class;
                            case "float" -> PrimitiveFloat.class;
                            case "Float" -> BoxedFloat.class;
                            default -> throw new AssertionError("kind " + parts[0]);
                        };
                lines.add("rust\t" + parts[0] + "\t" + parts[1] + "\t" + parts[2] + "\t" + read(parts[2], kind));
            }
        }
        Files.write(out.resolve("java.floats.txt"), lines);
    }

    /** The field's JSON as Ekbatan's event writer saves it. */
    static String written(Object holder) {
        var text = EXACT.writeValueAsString(APP.valueToTree(holder));
        if (!text.startsWith("{\"value\":") || !text.endsWith("}")) {
            throw new AssertionError("written otherwise: " + text);
        }
        return text.substring("{\"value\":".length(), text.length() - 1);
    }

    static String read(String json, Class<?> kind) {
        try {
            var tree = EXACT.readTree("{\"value\":" + json + "}");
            var holder = APP.treeToValue(tree, kind);
            Object value = kind.getField("value").get(holder);
            return value == null ? "NULL" : value.toString();
        } catch (RuntimeException e) {
            return "REFUSED " + e.getClass().getSimpleName();
        } catch (ReflectiveOperationException e) {
            throw new AssertionError(e);
        }
    }

    static Map<String, Double> doubles() {
        var cases = new LinkedHashMap<String, Double>();
        cases.put("nan", Double.NaN);
        cases.put("negative-nan", Double.longBitsToDouble(0xfff8000000000000L));
        cases.put("infinity", Double.POSITIVE_INFINITY);
        cases.put("negative-infinity", Double.NEGATIVE_INFINITY);
        cases.put("zero", 0.0);
        cases.put("negative-zero", -0.0);
        cases.put("tenth", 0.1);
        cases.put("one", 1.0);
        cases.put("largest", Double.MAX_VALUE);
        cases.put("smallest", Double.MIN_VALUE);
        cases.put("negative-large", -1.0e20);
        return cases;
    }

    static Map<String, Float> floats() {
        var cases = new LinkedHashMap<String, Float>();
        cases.put("nan", Float.NaN);
        cases.put("negative-nan", Float.intBitsToFloat(0xffc00000));
        cases.put("infinity", Float.POSITIVE_INFINITY);
        cases.put("negative-infinity", Float.NEGATIVE_INFINITY);
        cases.put("zero", 0.0f);
        cases.put("negative-zero", -0.0f);
        cases.put("tenth", 0.1f);
        cases.put("one", 1.0f);
        cases.put("largest", Float.MAX_VALUE);
        cases.put("smallest", Float.MIN_VALUE);
        cases.put("negative-large", -1.0e20f);
        return cases;
    }
}
