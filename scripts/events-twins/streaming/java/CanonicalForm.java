import java.nio.file.Files;
import java.nio.file.Path;
import org.apache.avro.Schema;
import org.apache.avro.SchemaNormalization;

/**
 * Java's Parsing Canonical Form and fingerprint of each schema file given, one line each:
 * {@code path<TAB>form<TAB>fingerprint}. Run by ../canonical-form.sh.
 */
public class CanonicalForm {
    public static void main(String[] args) throws Exception {
        for (var file : args) {
            var schema = new Schema.Parser().parse(Files.readString(Path.of(file)));
            System.out.println(file + "\t" + SchemaNormalization.toParsingForm(schema) + "\t"
                    + SchemaNormalization.parsingFingerprint64(schema));
        }
    }
}
