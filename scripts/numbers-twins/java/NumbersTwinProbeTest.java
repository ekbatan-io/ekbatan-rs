package io.ekbatan.core.numbers_twins;

import java.math.BigDecimal;
import java.math.BigInteger;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import org.junit.jupiter.api.Test;
import tools.jackson.databind.DeserializationFeature;
import tools.jackson.databind.json.JsonMapper;

/**
 * A twin probe for ekbatan-rs, not a test of this repository: what Java Ekbatan reads from a JSON
 * value into a number field of an event, text above all, so the Rust port can read the same.
 * Copied into ekbatan-core's tests by ekbatan-rs's scripts/numbers-twins/run.sh, in a throwaway
 * clone. Each line of $NUMBERS_TWINS_INPUTS is one JSON value; $NUMBERS_TWINS_OUT/java.numbers.txt
 * gets:
 *
 * <ul>
 *   <li>{@code PROBE <field> <value> <result>}, ekbatan-py's format (its
 *       tests/fixtures/number_text/java.out): the field is one of Java's number types, the result
 *       {@code Type:value}, {@code null} or {@code REFUSED}. Read the way Ekbatan's handler reads
 *       an event: the JSON column's mapper (USE_BIG_DECIMAL_FOR_FLOATS) reads the tree, then the
 *       app's mapper (Jackson's defaults) {@code treeToValue};
 *   <li>{@code WHY <field> <value> <exception>}: the exception's class and message for each
 *       REFUSED, to read, not to compare;
 *   <li>{@code DIGITS <hex>}: each code point that starts ten Unicode digits 0 to 9, as Java's
 *       {@code Character.digit(c, 10)} reads them (whole numbers take any of them);
 *   <li>{@code JAVA <version>}: the JDK, whose Unicode version decides the digits.
 * </ul>
 */
class NumbersTwinProbeTest {

    static final JsonMapper APP = JsonMapper.builder().build();

    static final JsonMapper EXACT = JsonMapper.builder()
            .enable(DeserializationFeature.USE_BIG_DECIMAL_FOR_FLOATS)
            .build();

    public static class PByte {
        public byte v;
    }

    public static class BByte {
        public Byte v;
    }

    public static class PShort {
        public short v;
    }

    public static class BShort {
        public Short v;
    }

    public static class PInt {
        public int v;
    }

    public static class BInt {
        public Integer v;
    }

    public static class PLong {
        public long v;
    }

    public static class BLong {
        public Long v;
    }

    public static class BBigInteger {
        public BigInteger v;
    }

    public static class PFloat {
        public float v;
    }

    public static class BFloat {
        public Float v;
    }

    public static class PDouble {
        public double v;
    }

    public static class BDouble {
        public Double v;
    }

    public static class BBigDecimal {
        public BigDecimal v;
    }

    static final Object[][] FIELDS = {
        {"byte", PByte.class},
        {"Byte", BByte.class},
        {"short", PShort.class},
        {"Short", BShort.class},
        {"int", PInt.class},
        {"Integer", BInt.class},
        {"long", PLong.class},
        {"Long", BLong.class},
        {"BigInteger", BBigInteger.class},
        {"float", PFloat.class},
        {"Float", BFloat.class},
        {"double", PDouble.class},
        {"Double", BDouble.class},
        {"BigDecimal", BBigDecimal.class},
    };

    @Test
    void probe() throws Exception {
        var inputs = Files.readAllLines(Path.of(System.getenv("NUMBERS_TWINS_INPUTS")));
        var lines = new ArrayList<String>();
        lines.add("JAVA " + System.getProperty("java.version"));
        for (var field : FIELDS) {
            for (var in : inputs) {
                String result;
                String why = null;
                try {
                    var read = APP.treeToValue(EXACT.readTree("{\"v\":" + in + "}"), (Class<?>) field[1]);
                    var v = read.getClass().getField("v").get(read);
                    result = v == null ? "null" : v.getClass().getSimpleName() + ":" + v;
                } catch (Exception e) {
                    result = "REFUSED";
                    why = e.getClass().getSimpleName() + ": "
                            + String.valueOf(e.getMessage()).lines().findFirst().orElse("");
                }
                lines.add("PROBE " + field[0] + " " + in + " " + result);
                if (why != null) {
                    lines.add("WHY " + field[0] + " " + in + " " + why);
                }
            }
        }
        for (int c = 0; c <= Character.MAX_CODE_POINT; c++) {
            if (Character.digit(c, 10) == 0) {
                for (int d = 1; d < 10; d++) {
                    if (Character.digit(c + d, 10) != d) {
                        throw new AssertionError("digits not in a row at " + Integer.toHexString(c));
                    }
                }
                lines.add("DIGITS " + Integer.toHexString(c));
            }
        }
        long digits = java.util.stream.IntStream.rangeClosed(0, Character.MAX_CODE_POINT)
                .filter(c -> Character.digit(c, 10) >= 0)
                .count();
        lines.add("DIGITCOUNT " + digits);
        Files.write(Path.of(System.getenv("NUMBERS_TWINS_OUT"), "java.numbers.txt"), lines);
    }
}
