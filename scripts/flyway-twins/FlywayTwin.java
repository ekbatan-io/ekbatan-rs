// Real Flyway 13.10.3 for the twin runs (wallet-example/tests/flyway_twins.rs): reads one request
// per line on stdin, answers one JSON line per request on stdout.
//
// A request is tab-separated `key=value` pairs, values escaped as `\\`, `\t`, `\n`, `\r`; a key
// may repeat. `op` says what to do:
//
//   op=flyway  url, user, password, command (migrate, validate, repair, baseline, info),
//              location (a folder), debug (true: Flyway's DEBUG on, as `-X`), timeout (seconds;
//              Flyway can hang), and any Flyway setting by its property name
//              (`flyway.outOfOrder=true`, `flyway.placeholders.x=y`).
//              Answers {"outcome": ..., "error": ..., "logs": [{"level", "message"}]}; a command
//              that doesn't end in time answers the error kind "timeout" and is left running.
//   op=read    url, user, password, dialect (postgres, mysql, sqlite), table, query (repeatable).
//              Answers {"history", "shape", "objects", "queries"}: the history rows, the history
//              table's definition, the schema's tables and indexes, and each query's rows.
//   op=exec    url, user, password, sql (repeatable): runs each statement. Answers {"ok": true}.
//
// SQLite has no login: its requests carry the url alone (user and password null).
//
// The password is never written out.

import java.io.BufferedReader;
import java.io.FileDescriptor;
import java.io.FileOutputStream;
import java.io.InputStreamReader;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.ResultSet;
import java.sql.ResultSetMetaData;
import java.sql.SQLException;
import java.sql.Statement;
import java.util.ArrayList;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import org.flywaydb.core.Flyway;
import org.flywaydb.core.api.FlywayException;
import org.flywaydb.core.api.MigrationInfo;
import org.flywaydb.core.api.MigrationInfoService;
import org.flywaydb.core.api.exception.FlywayValidateException;
import org.flywaydb.core.api.logging.Log;
import org.flywaydb.core.api.logging.LogCreator;
import org.flywaydb.core.api.logging.LogFactory;
import org.flywaydb.core.api.logging.LogLevel;
import org.flywaydb.core.api.output.BaselineResult;
import org.flywaydb.core.api.output.MigrateOutput;
import org.flywaydb.core.api.output.MigrateResult;
import org.flywaydb.core.api.output.RepairOutput;
import org.flywaydb.core.api.output.RepairResult;
import org.flywaydb.core.api.output.ValidateResult;
import org.flywaydb.core.internal.exception.FlywayMigrateException;

public final class FlywayTwin {

    /** Where the lines Flyway logs on this thread go: {level, message}. */
    static final ThreadLocal<List<String[]>> LINES = new ThreadLocal<>();

    /** Each command runs on a thread of its own, so a hung one can be left behind. */
    static final ExecutorService COMMANDS = Executors.newCachedThreadPool(r -> {
        Thread t = new Thread(r, "flyway-command");
        t.setDaemon(true);
        return t;
    });

    static void log(String level, String message) {
        List<String[]> lines = LINES.get();
        if (lines != null) {
            lines.add(new String[] {level, message});
        }
    }

    /** Named in Flyway's `loggers` setting; Flyway makes one per configuration. */
    public static final class Creator implements LogCreator {
        public Creator() {}

        @Override
        public Log createLogger(Class<?> clazz) {
            return new Captured();
        }
    }

    static final class Captured implements Log {
        @Override
        public void debug(String message) {
            log("DEBUG", message);
        }

        @Override
        public void info(String message) {
            log("INFO", message);
        }

        @Override
        public void warn(String message) {
            log("WARN", message);
        }

        @Override
        public void error(String message) {
            log("ERROR", message);
        }

        @Override
        public void error(String message, Exception e) {
            log("ERROR", message);
        }

        @Override
        public void notice(String message) {
            log("NOTICE", message);
        }
    }

    public static void main(String[] args) throws Exception {
        PrintStream out = new PrintStream(new FileOutputStream(FileDescriptor.out), true, StandardCharsets.UTF_8);
        // Anything else that prints goes to stderr, so it can't break the answers.
        System.setOut(new PrintStream(new FileOutputStream(FileDescriptor.err), true, StandardCharsets.UTF_8));
        BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
        String line;
        while ((line = in.readLine()) != null) {
            if (line.isEmpty()) {
                continue;
            }
            Map<String, List<String>> request = parse(line);
            String op = one(request, "op");
            Object answer;
            try {
                answer = switch (op) {
                    case "flyway" -> flyway(request);
                    case "read" -> read(request);
                    case "exec" -> exec(request);
                    case "quit" -> null;
                    default -> throw new IllegalArgumentException("unknown op " + op);
                };
            } catch (Throwable t) {
                Map<String, Object> failure = new LinkedHashMap<>();
                failure.put("harnessError", t.toString());
                answer = failure;
            }
            if ("quit".equals(op)) {
                break;
            }
            out.println(json(answer));
        }
    }

    // -- flyway ---------------------------------------------------------------------------------

    static Object flyway(Map<String, List<String>> request) throws Exception {
        List<String[]> lines = Collections.synchronizedList(new ArrayList<>());
        LogFactory.setLogLevel("true".equals(one(request, "debug")) ? LogLevel.DEBUG : LogLevel.INFO);
        String timeout = one(request, "timeout");
        Future<Object[]> command = COMMANDS.submit(() -> {
            LINES.set(lines);
            try {
                return command(request);
            } finally {
                LINES.remove();
            }
        });
        Object[] result;
        try {
            result = command.get(timeout == null ? 300 : Long.parseLong(timeout), TimeUnit.SECONDS);
        } catch (TimeoutException e) {
            Map<String, Object> error = new LinkedHashMap<>();
            error.put("kind", "timeout");
            error.put("message", "no answer within " + timeout + " s");
            result = new Object[] {null, error};
        }
        Map<String, Object> answer = new LinkedHashMap<>();
        answer.put("outcome", result[0]);
        answer.put("error", result[1]);
        List<Object> logs = new ArrayList<>();
        synchronized (lines) {
            for (String[] l : lines) {
                Map<String, Object> entry = new LinkedHashMap<>();
                entry.put("level", l[0]);
                entry.put("message", l[1]);
                logs.add(entry);
            }
        }
        answer.put("logs", logs);
        return answer;
    }

    /** Runs the command: {outcome, error}. */
    static Object[] command(Map<String, List<String>> request) {
        Map<String, String> props = new LinkedHashMap<>();
        for (Map.Entry<String, List<String>> entry : request.entrySet()) {
            if (entry.getKey().startsWith("flyway.")) {
                props.put(entry.getKey(), String.join(",", entry.getValue()));
            }
        }
        Object outcome = null;
        Map<String, Object> error = null;
        try {
            Flyway flyway = Flyway.configure()
                    .configuration(props)
                    .dataSource(one(request, "url"), one(request, "user"), one(request, "password"))
                    .locations("filesystem:" + one(request, "location"))
                    .loggers(Creator.class.getName())
                    .load();
            outcome = switch (one(request, "command")) {
                case "migrate" -> migrate(flyway.migrate());
                case "validate" -> validate(flyway.validateWithResult());
                case "repair" -> repair(flyway.repair());
                case "baseline" -> baseline(flyway.baseline());
                case "info" -> info(flyway.info());
                default -> throw new IllegalArgumentException("unknown command");
            };
        } catch (Exception e) {
            error = new LinkedHashMap<>();
            error.put("kind", kind(e));
            error.put("class", e.getClass().getName());
            error.put("message", e.getMessage());
            List<String> causes = new ArrayList<>();
            for (Throwable c = e.getCause(); c != null && causes.size() < 5; c = c.getCause()) {
                causes.add(c.getClass().getName() + ": " + c.getMessage());
            }
            error.put("causes", causes);
            if (e instanceof FlywayMigrateException m) {
                error.put("executableInTransaction", m.isExecutableInTransaction());
            }
        }
        return new Object[] {outcome, error};
    }

    static String kind(Exception e) {
        if (e instanceof FlywayValidateException) {
            return "validate";
        }
        if (e instanceof FlywayMigrateException) {
            return "failed";
        }
        if (e instanceof FlywayException) {
            return "other";
        }
        return "error";
    }

    static Object migrate(MigrateResult r) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("command", "migrate");
        m.put("initialSchemaVersion", r.initialSchemaVersion);
        m.put("targetSchemaVersion", r.targetSchemaVersion);
        m.put("migrationsExecuted", r.migrationsExecuted);
        List<Object> list = new ArrayList<>();
        for (MigrateOutput o : r.migrations) {
            Map<String, Object> e = new LinkedHashMap<>();
            e.put("category", o.category);
            e.put("version", o.version);
            e.put("description", o.description);
            e.put("type", o.type);
            e.put("filepath", o.filepath);
            e.put("executionTime", o.executionTime);
            list.add(e);
        }
        m.put("migrations", list);
        m.put("warnings", r.warnings);
        m.put("schemaName", r.schemaName);
        m.put("success", r.success);
        return m;
    }

    static Object validate(ValidateResult r) {
        if (!r.validationSuccessful) {
            // What Flyway.validate() does with the same result.
            throw new FlywayValidateException(r.errorDetails, r.getAllErrorMessages());
        }
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("command", "validate");
        m.put("validateCount", r.validateCount);
        m.put("warnings", r.warnings);
        return m;
    }

    static Object repair(RepairResult r) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("command", "repair");
        m.put("repairActions", r.repairActions);
        m.put("migrationsRemoved", outputs(r.migrationsRemoved));
        m.put("migrationsDeleted", outputs(r.migrationsDeleted));
        m.put("migrationsAligned", outputs(r.migrationsAligned));
        m.put("warnings", r.warnings);
        return m;
    }

    static List<Object> outputs(List<RepairOutput> outputs) {
        List<Object> list = new ArrayList<>();
        if (outputs != null) {
            for (RepairOutput o : outputs) {
                Map<String, Object> e = new LinkedHashMap<>();
                e.put("version", o.version);
                e.put("description", o.description);
                e.put("filepath", o.filepath);
                list.add(e);
            }
        }
        return list;
    }

    static Object baseline(BaselineResult r) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("command", "baseline");
        m.put("successfullyBaselined", r.successfullyBaselined);
        m.put("baselineVersion", r.baselineVersion);
        m.put("warnings", r.warnings);
        return m;
    }

    static Object info(MigrationInfoService s) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("command", "info");
        MigrationInfo current = s.current();
        m.put("current", current == null || current.getVersion() == null ? null : current.getVersion().getVersion());
        List<Object> list = new ArrayList<>();
        for (MigrationInfo i : s.all()) {
            Map<String, Object> e = new LinkedHashMap<>();
            e.put("version", i.getVersion() == null ? null : i.getVersion().getVersion());
            e.put("description", i.getDescription());
            e.put("type", i.getType().name());
            e.put("script", i.getScript());
            e.put("checksum", i.getChecksum());
            e.put("installedRank", i.getInstalledRank());
            e.put("installedBy", i.getInstalledBy());
            e.put("state", i.getState().getDisplayName());
            list.add(e);
        }
        m.put("all", list);
        return m;
    }

    // -- read and exec --------------------------------------------------------------------------

    static Object read(Map<String, List<String>> request) throws SQLException {
        boolean postgres = "postgres".equals(one(request, "dialect"));
        boolean sqlite = "sqlite".equals(one(request, "dialect"));
        String table = one(request, "table");
        Map<String, Object> answer = new LinkedHashMap<>();
        try (Connection c = DriverManager.getConnection(one(request, "url"), one(request, "user"), one(request, "password"))) {
            answer.put("history", tryRows(c, "SELECT installed_rank, version, description, type, script, checksum, "
                    + "installed_by, success, installed_on, execution_time FROM " + table + " ORDER BY installed_rank"));
            List<Object> shape = new ArrayList<>();
            if (postgres) {
                shape.add(tryRows(c, "SELECT column_name, data_type, character_maximum_length, is_nullable, column_default "
                        + "FROM information_schema.columns WHERE table_schema = current_schema() AND table_name = '" + table
                        + "' ORDER BY ordinal_position"));
                shape.add(tryRows(c, "SELECT indexname, indexdef FROM pg_indexes WHERE schemaname = current_schema() "
                        + "AND tablename = '" + table + "' ORDER BY indexname"));
                shape.add(tryRows(c, "SELECT conname, pg_get_constraintdef(oid) FROM pg_constraint "
                        + "WHERE conrelid = to_regclass('" + table + "') ORDER BY conname"));
            } else if (sqlite) {
                // the table's and its indexes' CREATE statements, as SQLite keeps them
                shape.add(tryRows(c, "SELECT type, name, sql FROM sqlite_schema WHERE tbl_name = '" + table
                        + "' ORDER BY type, name"));
            } else {
                shape.add(tryRows(c, "SHOW CREATE TABLE " + table));
            }
            answer.put("shape", shape);
            List<Object> objects = new ArrayList<>();
            if (postgres) {
                objects.add(tryRows(c, "SELECT table_name, table_type FROM information_schema.tables "
                        + "WHERE table_schema = current_schema() ORDER BY 1"));
                objects.add(tryRows(c, "SELECT indexname, indexdef FROM pg_indexes WHERE schemaname = current_schema() "
                        + "ORDER BY 1"));
            } else if (sqlite) {
                objects.add(tryRows(c, "SELECT name, type FROM sqlite_schema WHERE type IN ('table', 'view') "
                        + "ORDER BY 1"));
                objects.add(tryRows(c, "SELECT tbl_name, name, sql FROM sqlite_schema WHERE type = 'index' "
                        + "ORDER BY 1, 2"));
            } else {
                objects.add(tryRows(c, "SELECT table_name, table_type FROM information_schema.tables "
                        + "WHERE table_schema = DATABASE() ORDER BY 1"));
                objects.add(tryRows(c, "SELECT table_name, index_name, column_name FROM information_schema.statistics "
                        + "WHERE table_schema = DATABASE() ORDER BY 1, 2, seq_in_index"));
            }
            answer.put("objects", objects);
            List<Object> queries = new ArrayList<>();
            for (String q : request.getOrDefault("query", List.of())) {
                queries.add(tryRows(c, q));
            }
            answer.put("queries", queries);
        }
        return answer;
    }

    /** The rows as text (NULL as null), or {"sqlError": message} when the query fails. */
    static Object tryRows(Connection c, String sql) {
        try (Statement s = c.createStatement(); ResultSet rs = s.executeQuery(sql)) {
            ResultSetMetaData md = rs.getMetaData();
            List<Object> rows = new ArrayList<>();
            while (rs.next()) {
                List<Object> row = new ArrayList<>();
                for (int i = 1; i <= md.getColumnCount(); i++) {
                    row.add(rs.getString(i));
                }
                rows.add(row);
            }
            return rows;
        } catch (SQLException e) {
            // MariaDB's driver numbers its connections in its messages: left out, so two reads
            // of the same state answer the same.
            Map<String, Object> m = new LinkedHashMap<>();
            m.put("sqlError", e.getSQLState() + " " + e.getMessage().replaceAll("\\(conn=\\d+\\) ", ""));
            return m;
        }
    }

    static Object exec(Map<String, List<String>> request) throws SQLException {
        try (Connection c = DriverManager.getConnection(one(request, "url"), one(request, "user"), one(request, "password"))) {
            for (String sql : request.getOrDefault("sql", List.of())) {
                try (Statement s = c.createStatement()) {
                    s.execute(sql);
                }
            }
        }
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("ok", true);
        return m;
    }

    // -- the wire -------------------------------------------------------------------------------

    static Map<String, List<String>> parse(String line) {
        Map<String, List<String>> request = new LinkedHashMap<>();
        for (String pair : line.split("\t", -1)) {
            int at = pair.indexOf('=');
            if (at < 0) {
                continue;
            }
            String key = pair.substring(0, at);
            request.computeIfAbsent(key, k -> new ArrayList<>()).add(unescape(pair.substring(at + 1)));
        }
        return request;
    }

    static String unescape(String text) {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < text.length(); i++) {
            char ch = text.charAt(i);
            if (ch == '\\' && i + 1 < text.length()) {
                char next = text.charAt(++i);
                sb.append(switch (next) {
                    case 't' -> '\t';
                    case 'n' -> '\n';
                    case 'r' -> '\r';
                    default -> next;
                });
            } else {
                sb.append(ch);
            }
        }
        return sb.toString();
    }

    static String one(Map<String, List<String>> request, String key) {
        List<String> values = request.get(key);
        return values == null || values.isEmpty() ? null : values.get(0);
    }

    static String json(Object value) {
        StringBuilder sb = new StringBuilder();
        write(sb, value);
        return sb.toString();
    }

    static void write(StringBuilder sb, Object value) {
        if (value == null) {
            sb.append("null");
        } else if (value instanceof String s) {
            sb.append('"');
            for (int i = 0; i < s.length(); i++) {
                char ch = s.charAt(i);
                switch (ch) {
                    case '"' -> sb.append("\\\"");
                    case '\\' -> sb.append("\\\\");
                    case '\n' -> sb.append("\\n");
                    case '\r' -> sb.append("\\r");
                    case '\t' -> sb.append("\\t");
                    default -> {
                        if (ch < 0x20) {
                            sb.append(String.format("\\u%04x", (int) ch));
                        } else {
                            sb.append(ch);
                        }
                    }
                }
            }
            sb.append('"');
        } else if (value instanceof Number || value instanceof Boolean) {
            sb.append(value);
        } else if (value instanceof Map<?, ?> map) {
            sb.append('{');
            boolean first = true;
            for (Map.Entry<?, ?> e : map.entrySet()) {
                if (!first) {
                    sb.append(',');
                }
                first = false;
                write(sb, String.valueOf(e.getKey()));
                sb.append(':');
                write(sb, e.getValue());
            }
            sb.append('}');
        } else if (value instanceof List<?> list) {
            sb.append('[');
            for (int i = 0; i < list.size(); i++) {
                if (i > 0) {
                    sb.append(',');
                }
                write(sb, list.get(i));
            }
            sb.append(']');
        } else {
            write(sb, value.toString());
        }
    }

    private FlywayTwin() {}
}
