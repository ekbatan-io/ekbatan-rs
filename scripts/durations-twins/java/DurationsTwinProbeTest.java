package io.ekbatan.core.durations_twins;

import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Duration;
import java.util.ArrayList;
import java.util.List;
import java.util.Random;
import org.junit.jupiter.api.Test;
import tools.jackson.databind.DeserializationFeature;
import tools.jackson.databind.json.JsonMapper;

/**
 * A twin probe for ekbatan-rs, not a test of this repository: what Java Ekbatan's Jackson 3 writes
 * for a java.time.Duration, and what it reads back, valid and invalid, so the Rust port can do the
 * same. Copied into ekbatan-core's tests by ekbatan-rs's scripts/durations-twins/run.sh, in a
 * throwaway clone. It writes java.durations.txt in $DURATIONS_TWINS_OUT:
 *
 * <ul>
 *   <li>{@code write<TAB>seconds,nanos<TAB>text}: the Duration, and the JSON Jackson wrote for it;
 *   <li>{@code read<TAB>input<TAB>default<TAB>exact}: a JSON value read into a Duration field, by
 *       the default mapper ({@code readValue}) and by the event handler's way (a tree read by the
 *       mapper Ekbatan's JSON columns use, then {@code treeToValue}): {@code seconds,nanos}, {@code
 *       NULL}, or {@code REFUSED} and the exception's class;
 *   <li>{@code rust<TAB>seconds,nanos<TAB>text<TAB>read}: the text the Rust port wrote for a value
 *       ($DURATIONS_TWINS_RUST, when given), and what Java reads from it.
 * </ul>
 */
class DurationsTwinProbeTest {

    static final JsonMapper DEFAULT = JsonMapper.builder().build();
    static final JsonMapper EXACT = JsonMapper.builder()
            .enable(DeserializationFeature.USE_BIG_DECIMAL_FOR_FLOATS)
            .build();

    public static class Holder {
        public Duration value;

        public Holder() {}

        Holder(Duration value) {
            this.value = value;
        }
    }

    @Test
    void probe() throws Exception {
        var out = Path.of(System.getenv("DURATIONS_TWINS_OUT"));
        var lines = new ArrayList<String>();
        for (var d : cases()) {
            var text = DEFAULT.writeValueAsString(d);
            var field = DEFAULT.writeValueAsString(new Holder(d));
            if (!field.equals("{\"value\":" + text + "}")) {
                throw new AssertionError("a field is written otherwise: " + field + " for " + text);
            }
            lines.add("write\t" + d.getSeconds() + "," + d.getNano() + "\t" + text);
        }
        for (var input : Files.readAllLines(Path.of(System.getenv("DURATIONS_TWINS_INPUTS")))) {
            if (input.isBlank()) {
                continue;
            }
            lines.add("read\t" + input + "\t" + readDefault(input) + "\t" + readExact(input));
        }
        var rust = System.getenv("DURATIONS_TWINS_RUST");
        if (rust != null && !rust.isEmpty()) {
            for (var line : Files.readAllLines(Path.of(rust))) {
                var parts = line.split("\t");
                lines.add("rust\t" + parts[0] + "\t" + parts[1] + "\t" + readExact(parts[1]));
            }
        }
        Files.write(out.resolve("java.durations.txt"), lines);
    }

    static String readDefault(String json) {
        try {
            return shown(DEFAULT.readValue("{\"value\":" + json + "}", Holder.class).value);
        } catch (RuntimeException e) {
            return "REFUSED " + e.getClass().getSimpleName();
        }
    }

    static String readExact(String json) {
        try {
            var tree = EXACT.readTree("{\"value\":" + json + "}");
            return shown(EXACT.treeToValue(tree, Holder.class).value);
        } catch (RuntimeException e) {
            return "REFUSED " + e.getClass().getSimpleName();
        }
    }

    static String shown(Duration d) {
        return d == null ? "NULL" : d.getSeconds() + "," + d.getNano();
    }

    static List<Duration> cases() {
        var list = new ArrayList<Duration>();
        long[][] special = {
            {0, 0},
            {1, 500_000_000},
            {-2, 500_000_000},
            {-1, 500_000_000},
            {-3601, 500_000_000},
            {93784, 5_000},
            {0, 1},
            {0, 1_000},
            {-1, 999_999_000},
            {-1, 999_999_999},
            {31_536_000, 0},
            {31_622_400, 0},
            {60, 0},
            {-60, 0},
            {3600, 0},
            {3660, 0},
            {3601, 0},
            {-3601, 0},
            {59, 999_999_999},
            {86_400, 0},
            {-86_400, 1},
            {1_000_000_000_000L, 0},
            {-1_000_000_000_000L, 1},
            // chrono's TimeDelta: i64::MAX milliseconds either way.
            {9_223_372_036_854_775L, 807_000_000},
            {-9_223_372_036_854_776L, 193_000_000},
            // Java's own limits.
            {Long.MAX_VALUE, 999_999_999},
            {Long.MIN_VALUE, 0},
            {Long.MAX_VALUE, 0},
            {Long.MIN_VALUE, 1},
        };
        for (var s : special) {
            list.add(Duration.ofSeconds(s[0], s[1]));
        }
        var r = new Random(4242);
        for (var i = 0; i < 2000; i++) {
            long seconds = switch (i % 5) {
                case 0 -> r.nextInt(200) - 100;
                case 1 -> r.nextLong() % 10_000_000L;
                case 2 -> r.nextLong() % 9_223_372_036_854_775L;
                case 3 -> r.nextLong();
                default -> (r.nextInt(100_000) - 50_000) * (r.nextBoolean() ? 3600L : 60L);
            };
            int nanos = switch (i % 4) {
                case 0 -> 0;
                case 1 -> r.nextInt(1000) * 1_000_000;
                case 2 -> r.nextInt(1_000_000) * 1_000;
                default -> r.nextInt(1_000_000_000);
            };
            list.add(Duration.ofSeconds(seconds, nanos));
        }
        return list;
    }
}
