import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Duration;
import java.time.format.DateTimeParseException;

/**
 * The Java side of the duration twin run (run.sh): each line of {@code inputs.txt}, read with
 * {@link Duration#parse}, written to {@code java.txt} as the input, a tab, and either the seconds
 * and nanoseconds as {@code Duration} shows them ({@code getSeconds()}, {@code getNano()}) or
 * {@code refused}: the form the Rust side writes to {@code rust.txt}.
 */
public class Twin {
    public static void main(String[] args) throws IOException {
        var dir = Path.of(args[0]);
        var out = new StringBuilder();
        for (var text : Files.readAllLines(dir.resolve("inputs.txt"), StandardCharsets.UTF_8)) {
            String result;
            try {
                var duration = Duration.parse(text);
                result = duration.getSeconds() + " " + duration.getNano();
            } catch (DateTimeParseException e) {
                result = "refused";
            }
            out.append(text).append('\t').append(result).append('\n');
        }
        Files.writeString(dir.resolve("java.txt"), out.toString(), StandardCharsets.UTF_8);
    }
}
