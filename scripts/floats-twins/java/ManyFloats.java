import java.io.BufferedWriter;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Random;

/**
 * The deep run of the floats twin check (scripts/floats-twins/run.sh --many): Java's
 * Double.toString and Float.toString, what Jackson writes for a double and a float, for N random
 * finite values of each, by their bits, half of them subnormal-heavy. Run as a single-file program:
 * java ManyFloats.java N OUT_FILE. Each line: kind TAB hex bits TAB text.
 */
public class ManyFloats {
    public static void main(String[] args) throws Exception {
        var n = Integer.parseInt(args[0]);
        var random = new Random(20261226);
        try (BufferedWriter out = Files.newBufferedWriter(Path.of(args[1]))) {
            for (var i = 0; i < n; i++) {
                var bits = i % 4 == 0 ? random.nextLong() & 0x000f_ffff_ffff_ffffL : random.nextLong();
                var value = Double.longBitsToDouble(bits);
                if (Double.isFinite(value)) {
                    out.write("double\t" + Long.toHexString(bits) + "\t" + Double.toString(value) + "\n");
                }
                var fbits = i % 4 == 0 ? random.nextInt() & 0x007f_ffff : random.nextInt();
                var single = Float.intBitsToFloat(fbits);
                if (Float.isFinite(single)) {
                    out.write("float\t" + Integer.toHexString(fbits) + "\t" + Float.toString(single) + "\n");
                }
            }
        }
    }
}
