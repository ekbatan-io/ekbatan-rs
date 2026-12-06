import com.cronutils.model.Cron;
import com.cronutils.model.CronType;
import com.cronutils.model.definition.CronDefinitionBuilder;
import com.cronutils.model.time.ExecutionTime;
import com.cronutils.parser.CronParser;
import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.time.OffsetDateTime;
import java.time.ZoneId;
import java.time.ZonedDateTime;
import java.time.format.DateTimeFormatter;
import java.util.EnumMap;
import java.util.Map;
import java.util.Optional;

/**
 * Java db-scheduler's cron engine, as its CronSchedule runs it: cron-utils 9.2.1, one CronParser
 * per CronType, ExecutionTime.forCron(cron).nextExecution(lastDone) in the schedule's zone, each
 * time chained from the one before.
 *
 * Reads lines "style TAB pattern TAB zone TAB start(ISO offset) TAB count" (the pattern escaped: a
 * tab as backslash-t, a backslash as two) and answers each with one line: "OK TAB t1 TAB t2 ...",
 * "END TAB t1 ..." when cron-utils runs out of times, "ERR TAB class TAB message" when it refuses
 * the pattern, or "RUNERR TAB class: message TAB t1 ..." when it throws while computing a time
 * (the times are the ones it gave before that).
 *
 * The same protocol as ekbatan-py's QuartzOracle, with the style added.
 */
public class CronOracle {
  public static void main(String[] args) throws Exception {
    Map<CronType, CronParser> parsers = new EnumMap<>(CronType.class);
    for (CronType type : CronType.values()) {
      parsers.put(type, new CronParser(CronDefinitionBuilder.instanceDefinitionFor(type)));
    }
    BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
    PrintStream out = new PrintStream(System.out, false, StandardCharsets.UTF_8);
    String line;
    while ((line = in.readLine()) != null) {
      String[] f = line.split("\t", -1);
      StringBuilder sb = new StringBuilder();
      ExecutionTime et;
      try {
        Cron cron = parsers.get(CronType.valueOf(f[0])).parse(unescape(f[1]));
        et = ExecutionTime.forCron(cron);
      } catch (Throwable e) {
        out.println("ERR\t" + e.getClass().getSimpleName() + "\t" + clean(e.getMessage()));
        continue;
      }
      ZonedDateTime t = OffsetDateTime.parse(f[3]).atZoneSameInstant(ZoneId.of(f[2]));
      int n = Integer.parseInt(f[4]);
      String status = "OK";
      try {
        for (int i = 0; i < n; i++) {
          Optional<ZonedDateTime> next = et.nextExecution(t);
          if (next.isEmpty()) {
            status = "END";
            break;
          }
          t = next.get();
          sb.append('\t').append(t.format(DateTimeFormatter.ISO_OFFSET_DATE_TIME));
        }
      } catch (Throwable e) {
        status = "RUNERR\t" + e.getClass().getSimpleName() + ": " + clean(e.getMessage());
      }
      out.println(status + sb);
    }
    out.flush();
  }

  /** The pattern travels escaped, so that it can hold tabs: backslash-t, backslash-backslash. */
  private static String unescape(String text) {
    StringBuilder out = new StringBuilder();
    for (int i = 0; i < text.length(); i++) {
      char c = text.charAt(i);
      if (c == '\\' && i + 1 < text.length()) {
        char next = text.charAt(++i);
        out.append(next == 't' ? '\t' : next == 'n' ? '\n' : next);
      } else {
        out.append(c);
      }
    }
    return out.toString();
  }

  private static String clean(String message) {
    return String.valueOf(message).replace('\t', ' ').replace('\n', ' ');
  }
}
