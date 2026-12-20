package io.ekbatan.test.events_twins;

import static io.ekbatan.core.action.ActionExecutor.Builder.actionExecutor;
import static io.ekbatan.core.action.ActionRegistry.Builder.actionRegistry;
import static io.ekbatan.core.config.DataSourceConfig.Builder.dataSourceConfig;
import static io.ekbatan.core.persistence.ConnectionProvider.hikariConnectionProvider;
import static io.ekbatan.core.repository.RepositoryRegistry.Builder.repositoryRegistry;
import static io.ekbatan.core.shard.DatabaseRegistry.Builder.databaseRegistry;
import static io.ekbatan.events.localeventhandler.EventHandlerRegistry.eventHandlerRegistry;
import static io.ekbatan.events.localeventhandler.job.EventFanoutJob.eventFanoutJob;
import static io.ekbatan.events.localeventhandler.job.EventHandlingJob.eventHandlingJob;

import com.fasterxml.jackson.annotation.JsonCreator;
import com.fasterxml.jackson.annotation.JsonProperty;
import io.ekbatan.core.action.Action;
import io.ekbatan.core.action.ActionExecutor;
import io.ekbatan.core.action.persister.event.single_table_json.SingleTableJsonEventPersister;
import io.ekbatan.core.domain.ModelEvent;
import io.ekbatan.core.persistence.ConnectionProvider;
import io.ekbatan.core.persistence.TransactionManager;
import io.ekbatan.core.repository.AbstractRepository;
import io.ekbatan.core.shard.DatabaseRegistry;
import io.ekbatan.core.shard.ShardIdentifier;
import io.ekbatan.events.localeventhandler.EventEnvelope;
import io.ekbatan.events.localeventhandler.EventHandler;
import io.ekbatan.events.localeventhandler.EventHandlerRegistry;
import io.ekbatan.events.localeventhandler.job.EventFanoutJob;
import io.ekbatan.events.localeventhandler.job.EventHandlingJob;
import io.ekbatan.events.localeventhandler.repository.EventEntityRepository;
import io.ekbatan.events.localeventhandler.repository.EventNotificationRepository;
import io.ekbatan.test.local_event_handler.note.models.events.NoteCreatedEvent;
import io.ekbatan.test.local_event_handler.widget.models.Widget;
import io.ekbatan.test.local_event_handler.widget.models.events.WidgetCreatedEvent;
import io.opentelemetry.sdk.OpenTelemetrySdk;
import io.opentelemetry.sdk.metrics.SdkMeterProvider;
import io.opentelemetry.sdk.metrics.data.MetricData;
import io.opentelemetry.sdk.testing.exporter.InMemoryMetricReader;
import java.math.BigDecimal;
import java.security.Principal;
import java.text.MessageFormat;
import java.time.Clock;
import java.time.Duration;
import java.time.Instant;
import java.time.LocalDate;
import java.time.LocalDateTime;
import java.time.LocalTime;
import java.time.OffsetDateTime;
import java.time.ZoneId;
import java.time.ZoneOffset;
import java.time.format.DateTimeFormatter;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.Set;
import java.util.TreeMap;
import java.util.UUID;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.logging.Handler;
import java.util.logging.Level;
import java.util.logging.LogManager;
import java.util.logging.LogRecord;
import java.util.logging.Logger;
import java.util.regex.Pattern;
import org.jooq.SQLDialect;
import org.jooq.impl.DSL;
import org.junit.jupiter.api.Test;
import tools.jackson.databind.ObjectMapper;

/**
 * The events twin check, Java's side (ekbatan-rs scripts/events-twins). Adapted from ekbatan-py's
 * parity-probes D-events, round2-N3 and G-domain-model. Prints `PROBE key: value` lines; the Rust
 * twin (wallet-example/tests/events_twins.rs) prints the same keys. Runs in a throwaway clone only.
 */
public abstract class EventsTwinProbe {

    // ------------------------------------------------------------------ logs and metrics

    static final InMemoryMetricReader METRICS = InMemoryMetricReader.createDelta();
    static volatile String SCEN = "setup";
    static final List<String[]> RECORDS = new CopyOnWriteArrayList<>();

    static {
        OpenTelemetrySdk.builder()
                .setMeterProvider(
                        SdkMeterProvider.builder().registerMetricReader(METRICS).build())
                .buildAndRegisterGlobal();
        var root = LogManager.getLogManager().getLogger("");
        for (var h : root.getHandlers()) root.removeHandler(h);
        root.setLevel(Level.ALL);
        root.addHandler(new Handler() {
            @Override
            public void publish(LogRecord r) {
                var name = r.getLoggerName() == null ? "?" : r.getLoggerName();
                if (!name.startsWith("io.ekbatan.events")) return;
                String msg;
                try {
                    msg = r.getParameters() == null || r.getParameters().length == 0
                            ? r.getMessage()
                            : MessageFormat.format(r.getMessage().replace("'", "''"), r.getParameters());
                } catch (Exception e) {
                    msg = r.getMessage();
                }
                var t = r.getThrown();
                RECORDS.add(new String[] {SCEN, level(r.getLevel()), msg, t == null ? "-" : t.getClass().getSimpleName()
                });
            }

            @Override
            public void flush() {}

            @Override
            public void close() {}
        });
        Logger.getLogger("io.ekbatan").setLevel(Level.ALL);
    }

    static String level(Level l) {
        if (l == Level.SEVERE) return "ERROR";
        if (l == Level.WARNING) return "WARN";
        if (l == Level.INFO) return "INFO";
        if (l == Level.FINE) return "DEBUG";
        return "TRACE";
    }

    // ------------------------------------------------------------------ the database, per subclass

    static final ShardIdentifier S0 = ShardIdentifier.DEFAULT;
    static final ShardIdentifier S1 = ShardIdentifier.of(1, 0);
    static final String EV = "eventlog.events";
    static final String NT = "eventlog.event_notifications";
    static final Instant T0 = Instant.parse("2026-01-01T10:00:00Z");
    static final ObjectMapper OM = new ObjectMapper();
    static final DateTimeFormatter F =
            DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm:ss").withZone(ZoneOffset.UTC);

    /** "pg", "mysql" or "mariadb". */
    protected abstract String dialect();

    protected abstract SQLDialect sqlDialect();

    /** JDBC URLs of shard 0, shard 1 and the replica of shard 0, each migrated; user and password. */
    protected abstract String[] urls();

    protected abstract String user();

    protected abstract String password();

    protected abstract AbstractRepository<Widget, ?, ?, UUID> widgetRepository(DatabaseRegistry registry);

    ConnectionProvider cp0;
    ConnectionProvider cp1;
    ConnectionProvider cpReplica;
    DatabaseRegistry reg;
    DatabaseRegistry replicaReg;

    ConnectionProvider cp(String url) {
        return hikariConnectionProvider(dataSourceConfig()
                .jdbcUrl(url)
                .username(user())
                .password(password())
                .maximumPoolSize(8)
                .build());
    }

    ConnectionProvider cpOf(ShardIdentifier s) {
        return s.equals(S0) ? cp0 : cp1;
    }

    // ------------------------------------------------------------------ helpers (the Rust twin has the same)

    static void p(String k, Object v) {
        System.out.println("PROBE " + k + ": " + v);
    }

    static UUID id(int n) {
        return UUID.fromString(String.format("00000000-0000-0000-0000-%012d", n));
    }

    static String lbl(String uuid) {
        return "e" + Long.parseLong(uuid.substring(24));
    }

    static String ts(Instant i) {
        return "'" + F.format(i) + "'";
    }

    static final Pattern TIMESTAMP = Pattern.compile("^(\\d{4}-\\d{2}-\\d{2})[ T](\\d{2}:\\d{2}:\\d{2})(\\.(\\d+))?$");

    /** A value as both sides print it: a timestamp as `yyyy-MM-dd HH:mm:ss[.ffffff]`. */
    static String norm(String v) {
        if (v == null) return "null";
        var m = TIMESTAMP.matcher(v);
        if (m.matches()) {
            var frac = m.group(4) == null ? "" : m.group(4).replaceAll("0+$", "");
            return m.group(1) + " " + m.group(2) + (frac.isEmpty() ? "" : "." + (frac + "000000").substring(0, 6));
        }
        return v;
    }

    static void exec(ConnectionProvider c, String sql) throws Exception {
        try (var conn = c.acquire();
                var st = conn.createStatement()) {
            st.execute(sql);
        }
    }

    static List<String> rows(ConnectionProvider c, String sql) throws Exception {
        var out = new ArrayList<String>();
        try (var conn = c.acquire();
                var st = conn.createStatement();
                var rs = st.executeQuery(sql)) {
            int n = rs.getMetaData().getColumnCount();
            while (rs.next()) {
                var sb = new StringBuilder();
                for (int i = 1; i <= n; i++) {
                    if (i > 1) sb.append(" | ");
                    sb.append(norm(rs.getString(i)));
                }
                out.add(sb.toString());
            }
        }
        return out;
    }

    static String one(ConnectionProvider c, String sql) throws Exception {
        return rows(c, sql).getFirst();
    }

    /** A JSON column as text. */
    String jsonText(String column) {
        return switch (dialect()) {
            case "pg" -> column + "::text";
            case "mysql" -> "CAST(" + column + " AS CHAR)";
            default -> column;
        };
    }

    static String bool(String column) {
        return "CASE WHEN " + column + " THEN 'true' ELSE 'false' END";
    }

    static String widgetPayload(int n, String extra) {
        return "{\"modelId\":\"m-" + n + "\",\"modelName\":\"Widget\",\"name\":\"name-" + n + "\",\"color\":\"red\""
                + extra + "}";
    }

    static String notePayload(int n) {
        return "{\"modelId\":\"m-" + n + "\",\"modelName\":\"Note\",\"widgetId\":\"w-" + n + "\",\"text\":\"t-" + n
                + "\"}";
    }

    static String eventSql(int n, String type, Instant date, String payload) {
        return "INSERT INTO " + EV + " (id, namespace, action_id, action_name, action_params, started_date,"
                + " completion_date, model_id, model_type, event_type, payload, event_date, delivered) VALUES ('"
                + id(n) + "', 'ns', '" + id(1000 + n) + "', 'SomeAction', '{\"k\":\"v\"}', " + ts(date) + ", "
                + ts(date) + ", " + (type == null ? "NULL" : "'m-" + n + "'") + ", "
                + (type == null ? "NULL" : "'Widget'") + ", " + (type == null ? "NULL" : "'" + type + "'") + ", "
                + (payload == null ? "NULL" : "'" + payload + "'") + ", " + ts(date) + ", FALSE)";
    }

    void event(ShardIdentifier s, int n, String type, Instant date, String payload) throws Exception {
        exec(cpOf(s), eventSql(n, type, date, payload));
    }

    static String notifSql(int n, int eventN, String handler, Instant nextRetry, Instant eventDate) {
        return "INSERT INTO " + NT + " (id, event_id, handler_name, namespace, action_id, action_name, action_params,"
                + " started_date, completion_date, model_id, model_type, event_type, payload, event_date, state,"
                + " attempts, next_retry_at, created_date, updated_date) VALUES ('" + id(500 + n) + "', '"
                + id(eventN) + "', '" + handler + "', 'ns', '" + id(1000 + eventN) + "', 'SomeAction', '{}', "
                + ts(eventDate) + ", " + ts(eventDate) + ", 'm-" + eventN + "', 'Widget', 'WidgetCreatedEvent', '"
                + widgetPayload(eventN, "") + "', " + ts(eventDate) + ", 'PENDING', 0, " + ts(nextRetry) + ", "
                + ts(eventDate) + ", " + ts(eventDate) + ")";
    }

    static final String NCOLS = "event_id, handler_name, state, attempts, next_retry_at, created_date, updated_date";

    void dumpNotifs(String prefix, ShardIdentifier s) throws Exception {
        var all = rows(cpOf(s), "SELECT " + NCOLS + " FROM " + NT + " ORDER BY event_id, handler_name");
        p(prefix + ".count", all.size());
        for (var r : all) {
            var parts = r.split(" \\| ", 2);
            var rest = parts[1].split(" \\| ");
            p(prefix + "." + lbl(parts[0]) + "." + rest[0], String.join(" | ", List.of(rest).subList(1, rest.length)));
        }
    }

    String state(ShardIdentifier s, int eventN, String handler) throws Exception {
        var r = rows(
                cpOf(s),
                "SELECT state, attempts, next_retry_at, updated_date FROM " + NT + " WHERE event_id = '" + id(eventN)
                        + "' AND handler_name = '" + handler + "'");
        return r.isEmpty() ? "none" : r.getFirst();
    }

    static Instant at(String normalized) {
        return Instant.parse(normalized.replace(' ', 'T') + "Z");
    }

    void clean() throws Exception {
        for (var c : List.of(cp0, cp1, cpReplica)) {
            exec(c, "DELETE FROM " + NT);
            exec(c, "DELETE FROM " + EV);
        }
    }

    static String err(ThrowingRunnable r) {
        try {
            r.run();
            return "ok";
        } catch (Throwable t) {
            return "refused: " + t.getMessage();
        }
    }

    interface ThrowingRunnable {
        void run() throws Exception;
    }

    static final class MutableClock extends Clock {
        volatile Instant now;

        MutableClock(Instant now) {
            this.now = now;
        }

        @Override
        public ZoneId getZone() {
            return ZoneOffset.UTC;
        }

        @Override
        public Clock withZone(ZoneId zone) {
            return this;
        }

        @Override
        public Instant instant() {
            return now;
        }
    }

    /** A same-simple-name event, for the collision checks. */
    static final class Other {
        static final class WidgetCreatedEvent extends ModelEvent<Widget> {
            WidgetCreatedEvent() {
                super("x", Widget.class);
            }
        }
    }

    static final AtomicInteger CURRENT = new AtomicInteger();
    static final AtomicInteger MAX = new AtomicInteger();

    /** A recording handler: "ok", "fail" (an exception), "error" (an Error) or "slow" (400 ms). */
    static final class Rec<E extends ModelEvent<?>> implements EventHandler<E> {
        final String name;
        final Class<E> type;
        final Set<String> aliases;
        final String mode;
        final List<EventEnvelope<E>> received = new CopyOnWriteArrayList<>();
        final List<String> order = Collections.synchronizedList(new ArrayList<>());

        Rec(String name, Class<E> type, String mode, Set<String> aliases) {
            this.name = name;
            this.type = type;
            this.mode = mode;
            this.aliases = aliases;
        }

        Rec(String name, Class<E> type, String mode) {
            this(name, type, mode, Set.of());
        }

        @Override
        public String name() {
            return name;
        }

        @Override
        public Set<String> aliases() {
            return aliases;
        }

        @Override
        public Class<E> eventType() {
            return type;
        }

        @Override
        public void handle(EventEnvelope<E> envelope) throws Exception {
            received.add(envelope);
            order.add(envelope.modelId);
            switch (mode) {
                case "fail" -> throw new RuntimeException("handler boom");
                case "error" -> throw new AssertionError("error boom");
                case "slow" -> {
                    int c = CURRENT.incrementAndGet();
                    MAX.accumulateAndGet(c, Math::max);
                    Thread.sleep(400);
                    CURRENT.decrementAndGet();
                }
                default -> {}
            }
        }
    }

    EventFanoutJob fanout(DatabaseRegistry r, EventHandlerRegistry h, Clock c, int batch) {
        return eventFanoutJob()
                .databaseRegistry(r)
                .eventHandlerRegistry(h)
                .clock(c)
                .batchSize(batch)
                .build();
    }

    EventHandlingJob handling(
            DatabaseRegistry r, EventHandlerRegistry h, Clock c, int batch, Duration retention, Duration cap) {
        return eventHandlingJob()
                .databaseRegistry(r)
                .eventHandlerRegistry(h)
                .objectMapper(OM)
                .clock(c)
                .batchSize(batch)
                .retentionWindow(retention)
                .maxBackoffCap(cap)
                .build();
    }

    EventHandlingJob handling(EventHandlerRegistry h, Clock c) {
        return handling(reg, h, c, 100, Duration.ofDays(7), Duration.ofMinutes(5));
    }

    // ------------------------------------------------------------------ the run

    @Test
    void probe() throws Exception {
        var u = urls();
        cp0 = cp(u[0]);
        cp1 = cp(u[1]);
        cpReplica = cp(u[2]);
        reg = databaseRegistry()
                .withDefaultDatabase(new TransactionManager(cp0, cp0, sqlDialect(), S0))
                .withDatabase(new TransactionManager(cp1, cp1, sqlDialect(), S1))
                .build();
        replicaReg = databaseRegistry()
                .withDefaultDatabase(new TransactionManager(cp0, cpReplica, sqlDialect(), S0))
                .build();
        var scenarios = new ThrowingRunnable[] {
            this::g_registry,
            this::w_persister,
            this::w_executor,
            this::f_fanout_and_happy_path,
            this::d_duplicates,
            this::b_backoff_schedule,
            this::x_expiry,
            this::e_errors_missing_alias,
            this::t_outcome_writes,
            this::r_replica,
            this::c_batches_concurrency_order,
            this::j_jobs,
            this::n_logs_and_metrics,
        };
        for (var s : scenarios) {
            clean();
            s.run();
        }
    }

    // ------------------------------------------------------------------ registry (C4, C5)

    void g_registry() {
        var a = new Rec<>("a", WidgetCreatedEvent.class, "ok", Set.of("a-old"));
        p("g.same_handler_twice", err(() -> eventHandlerRegistry().withHandler(a).withHandler(a)));
        p(
                "g.duplicate_name",
                err(() -> eventHandlerRegistry()
                        .withHandler(a)
                        .withHandler(new Rec<>("a", NoteCreatedEvent.class, "ok"))));
        p(
                "g.alias_equals_other_name",
                err(() -> eventHandlerRegistry()
                        .withHandler(a)
                        .withHandler(new Rec<>("b", NoteCreatedEvent.class, "ok", Set.of("a")))));
        p(
                "g.name_equals_other_alias",
                err(() -> eventHandlerRegistry()
                        .withHandler(a)
                        .withHandler(new Rec<>("a-old", NoteCreatedEvent.class, "ok"))));
        p(
                "g.alias_equals_own_name",
                err(() -> eventHandlerRegistry()
                        .withHandler(new Rec<>("c", NoteCreatedEvent.class, "ok", Set.of("c")))));
        p(
                "g.blank_alias",
                err(() -> eventHandlerRegistry()
                        .withHandler(new Rec<>("c", NoteCreatedEvent.class, "ok", Set.of(" ")))));
        p(
                "g.blank_name",
                err(() -> eventHandlerRegistry().withHandler(new Rec<>(" ", NoteCreatedEvent.class, "ok"))));
        var collision = err(() -> eventHandlerRegistry()
                .withHandler(a)
                .withHandler(new Rec<>("d", Other.WidgetCreatedEvent.class, "ok")));
        p("g.simple_name_collision", collision.substring(0, Math.max(0, collision.indexOf(" maps"))));
        var r = eventHandlerRegistry()
                .withHandler(a)
                .withHandler(new Rec<>("n1", NoteCreatedEvent.class, "ok"))
                .withHandler(new Rec<>("a2", WidgetCreatedEvent.class, "ok"))
                .build();
        p("g.handled_event_types", new ArrayList<>(r.handledEventTypes()));
        p("g.subscribers_widget", r.subscribersFor("WidgetCreatedEvent"));
        p("g.subscribers_unknown", r.subscribersFor("Nope"));
        p("g.lookup_alias", r.handlerFor("a-old").name());
        p("g.lookup_unknown", r.handlerFor("zzz") == null ? "none" : "found");
    }

    // ------------------------------------------------------------------ writing: the persister (W1, W2, W4-W6, W9, W10)

    public enum Color {
        RED
    }

    public record Nested(BigDecimal amount, String currency) {}

    public record FormatsParams(String kind, int count, BigDecimal amount, LocalDateTime localAt, byte[] raw) {}

    /** Every kind of value an event field may hold. */
    public static final class FormatsProbeEvent extends ModelEvent<Widget> {
        public final String text;
        public final long count;
        public final double ratio;
        public final BigDecimal amount;
        public final UUID reference;
        public final Instant at;
        public final LocalDateTime localAt;
        public final OffsetDateTime atUtcOffset;
        public final OffsetDateTime atOffset;
        public final LocalDate day;
        public final LocalTime clock;
        public final Color color;
        public final String missing;
        public final List<String> tags;
        public final Nested nested;
        public final boolean flag;
        public final byte[] raw;

        @JsonCreator
        public FormatsProbeEvent(
                @JsonProperty("modelId") String modelId,
                @JsonProperty("modelName") String modelName,
                @JsonProperty("text") String text,
                @JsonProperty("count") long count,
                @JsonProperty("ratio") double ratio,
                @JsonProperty("amount") BigDecimal amount,
                @JsonProperty("reference") UUID reference,
                @JsonProperty("at") Instant at,
                @JsonProperty("localAt") LocalDateTime localAt,
                @JsonProperty("atUtcOffset") OffsetDateTime atUtcOffset,
                @JsonProperty("atOffset") OffsetDateTime atOffset,
                @JsonProperty("day") LocalDate day,
                @JsonProperty("clock") LocalTime clock,
                @JsonProperty("color") Color color,
                @JsonProperty("missing") String missing,
                @JsonProperty("tags") List<String> tags,
                @JsonProperty("nested") Nested nested,
                @JsonProperty("flag") boolean flag,
                @JsonProperty("raw") byte[] raw) {
            super(modelId, Widget.class);
            this.text = text;
            this.count = count;
            this.ratio = ratio;
            this.amount = amount;
            this.reference = reference;
            this.at = at;
            this.localAt = localAt;
            this.atUtcOffset = atUtcOffset;
            this.atOffset = atOffset;
            this.day = day;
            this.clock = clock;
            this.color = color;
            this.missing = missing;
            this.tags = tags;
            this.nested = nested;
            this.flag = flag;
            this.raw = raw;
        }
    }

    static FormatsProbeEvent formatsEvent() {
        return new FormatsProbeEvent(
                "m-1",
                "Widget",
                "café € </tag> \"q\" \\ \n \u0001",
                1152921504606846976L,
                0.1,
                new BigDecimal("10.50"),
                UUID.fromString("f47ac10b-58cc-4372-a567-0e02b2c3d479"),
                Instant.parse("2025-01-01T00:00:00.120Z"),
                LocalDateTime.parse("2025-01-01T10:00:00.600"),
                OffsetDateTime.parse("2025-01-01T10:00:00Z"),
                OffsetDateTime.parse("2025-01-01T10:00:00.600+02:00"),
                LocalDate.parse("2025-01-31"),
                LocalTime.parse("10:15:30.600"),
                Color.RED,
                null,
                List.of("b", "a"),
                new Nested(new BigDecimal("5.00"), "EUR"),
                true,
                new byte[] {1, 2, (byte) 0xff, 0x3e});
    }

    static FormatsParams formatsParams() {
        return new FormatsParams(
                "probe", 5, new BigDecimal("1.50"), LocalDateTime.parse("2025-01-01T10:00:00.600"), new byte[] {
                    1, 2, (byte) 0xff
                });
    }

    static final String ECOLS = "id, namespace, action_id, action_name, started_date, completion_date, model_id,"
            + " model_type, event_type, event_date, ";

    void w_persister() throws Exception {
        var persister = new SingleTableJsonEventPersister(reg, OM);
        var started = Instant.parse("2025-01-15T10:00:00.123456Z");
        var completed = Instant.parse("2025-01-15T10:00:01Z");
        persister.persistActionEvents(
                "probe.ns",
                "FormatsAction",
                started,
                completed,
                formatsParams(),
                List.of(formatsEvent()),
                S0,
                id(900));
        var row = rows(
                        cp0,
                        "SELECT " + ECOLS + bool("delivered") + ", " + jsonText("action_params") + ", "
                                + jsonText("payload") + " FROM " + EV)
                .getFirst()
                .split(" \\| ");
        p("w.persister.rows", one(cp0, "SELECT count(*) FROM " + EV));
        p("w.persister.id_version", row[0].charAt(14));
        var names = List.of(
                "namespace",
                "action_id",
                "action_name",
                "started_date",
                "completion_date",
                "model_id",
                "model_type",
                "event_type",
                "event_date",
                "delivered",
                "action_params",
                "payload");
        for (int i = 0; i < names.size(); i++) p("w.persister." + names.get(i), row[i + 1]);
        // The payload read back into the event type.
        var payload = one(cp0, "SELECT " + jsonText("payload") + " FROM " + EV);
        var back = OM.readValue(payload, FormatsProbeEvent.class);
        var sent = formatsEvent();
        p(
                "w.persister.read_back_equal",
                List.of(
                        back.text.equals(sent.text),
                        back.count == sent.count,
                        back.ratio == sent.ratio,
                        back.amount.compareTo(sent.amount) == 0,
                        back.reference.equals(sent.reference),
                        back.at.equals(sent.at),
                        back.localAt.equals(sent.localAt),
                        back.atUtcOffset.isEqual(sent.atUtcOffset),
                        back.atOffset.isEqual(sent.atOffset),
                        back.day.equals(sent.day),
                        back.clock.equals(sent.clock),
                        back.color == sent.color,
                        back.missing == null,
                        back.tags.equals(sent.tags),
                        back.nested.amount().compareTo(sent.nested.amount()) == 0,
                        back.flag == sent.flag,
                        Arrays.equals(back.raw, sent.raw)));

        // An action that emitted nothing: one row with no event.
        clean();
        persister.persistActionEvents("probe.ns", "NoOpAction", started, completed, formatsParams(), List.of(), S0, id(901));
        var sentinel = rows(
                        cp0,
                        "SELECT " + ECOLS + bool("delivered") + ", " + jsonText("action_params") + ", "
                                + "CASE WHEN payload IS NULL THEN 'null' ELSE 'set' END FROM " + EV)
                .getFirst()
                .split(" \\| ");
        for (int i = 0; i < names.size(); i++) p("w.sentinel." + names.get(i), sentinel[i + 1]);

        // Refusals.
        var collision = err(() -> persister.persistActionEvents(
                "probe.ns",
                "CollisionAction",
                started,
                completed,
                formatsParams(),
                List.of(new WidgetCreatedEvent(io.ekbatan.core.domain.ShardedId.generate(Widget.class, S0), "n", "c"),
                        new Other.WidgetCreatedEvent()),
                S0,
                id(902)));
        p("w.refused.simple_name_collision", collision.substring(0, Math.max(0, collision.indexOf(" maps"))));
        p(
                "w.refused.list_params",
                err(() -> persister.persistActionEvents(
                        "probe.ns", "ListParams", started, completed, List.of("a"), List.of(), S0, id(903))));
        p(
                "w.refused.scalar_params",
                err(() -> persister.persistActionEvents(
                        "probe.ns", "ScalarParams", started, completed, "text", List.of(), S0, id(904))));
        p("w.refused.rows_written", one(cp0, "SELECT count(*) FROM " + EV));
    }

    // ------------------------------------------------------------------ writing: through the executor (W1, W2, W3, W8)

    /** Recolors the widget it was handed (not one read from the database). */
    public static final class WidgetRecolorAction extends Action<WidgetRecolorAction.Params, Widget> {
        public record Params(String color) {}

        volatile Widget handed;

        public WidgetRecolorAction(Clock clock) {
            super(clock);
        }

        @Override
        protected Widget perform(Principal principal, Params params) {
            var w = handed;
            return plan().update(w.copy()
                    .color(params.color())
                    .withEvent(new WidgetRecoloredEvent(w.id.getValue().toString(), params.color()))
                    .build());
        }
    }

    /** Renames the widget it was handed. */
    public static final class WidgetRenameAction extends Action<WidgetRenameAction.Params, Widget> {
        public record Params(String name) {}

        volatile Widget handed;

        public WidgetRenameAction(Clock clock) {
            super(clock);
        }

        @Override
        protected Widget perform(Principal principal, Params params) {
            var w = handed;
            return plan().update(w.copy()
                    .name(params.name())
                    .withEvent(new WidgetRenamedEvent(w.id.getValue().toString(), params.name()))
                    .build());
        }
    }

    /** Creates one widget on each shard. */
    public static final class TwoShardCreateAction extends Action<TwoShardCreateAction.Params, String> {
        public record Params(String name) {}

        public TwoShardCreateAction(Clock clock) {
            super(clock);
        }

        @Override
        protected String perform(Principal principal, Params params) {
            plan().add(Widget.createWidget(S0, params.name(), "red", clock.instant()).build());
            plan().add(Widget.createWidget(S1, params.name(), "blue", clock.instant()).build());
            return "ok";
        }
    }

    /** Changes nothing. */
    public static final class NoOpAction extends Action<NoOpAction.Params, String> {
        public record Params(String why) {}

        public NoOpAction(Clock clock) {
            super(clock);
        }

        @Override
        protected String perform(Principal principal, Params params) {
            return "ok";
        }
    }

    public static final class WidgetRecoloredEvent extends ModelEvent<Widget> {
        public final String color;

        @JsonCreator
        public WidgetRecoloredEvent(@JsonProperty("modelId") String modelId, @JsonProperty("color") String color) {
            super(modelId, Widget.class);
            this.color = color;
        }
    }

    public static final class WidgetRenamedEvent extends ModelEvent<Widget> {
        public final String name;

        @JsonCreator
        public WidgetRenamedEvent(@JsonProperty("modelId") String modelId, @JsonProperty("name") String name) {
            super(modelId, Widget.class);
            this.name = name;
        }
    }

    void w_executor() throws Exception {
        var clock = new MutableClock(T0);
        var recolor = new WidgetRecolorAction(clock);
        var rename = new WidgetRenameAction(clock);
        ActionExecutor executor = actionExecutor()
                .namespace("probe.ns")
                .databaseRegistry(reg)
                .objectMapper(OM)
                .clock(clock)
                .repositoryRegistry(repositoryRegistry()
                        .withModelRepository(Widget.class, widgetRepository(reg))
                        .build())
                .actionRegistry(actionRegistry()
                        .withAction(
                                io.ekbatan.test.local_event_handler.widget.action.WidgetCreateAction.class,
                                new io.ekbatan.test.local_event_handler.widget.action.WidgetCreateAction(clock))
                        .withAction(WidgetRecolorAction.class, recolor)
                        .withAction(WidgetRenameAction.class, rename)
                        .withAction(TwoShardCreateAction.class, new TwoShardCreateAction(clock))
                        .withAction(NoOpAction.class, new NoOpAction(clock))
                        .build())
                .build();
        Principal tester = () -> "tester";

        // W1: one created model, one row.
        Widget created = executor.execute(
                tester,
                io.ekbatan.test.local_event_handler.widget.action.WidgetCreateAction.class,
                new io.ekbatan.test.local_event_handler.widget.action.WidgetCreateAction.Params(S0, "alpha", "red"));
        var r = rows(
                        cp0,
                        "SELECT id, namespace, action_id, action_name, started_date, completion_date, model_id,"
                                + " model_type, event_type, event_date, " + bool("delivered") + ", "
                                + jsonText("payload") + " FROM " + EV)
                .getFirst()
                .split(" \\| ");
        p("w.executor.rows", one(cp0, "SELECT count(*) FROM " + EV));
        p("w.executor.id_version", r[0].charAt(14));
        p("w.executor.namespace", r[1]);
        p("w.executor.action_id_version", r[2].charAt(14));
        p("w.executor.action_name_is_the_action_type", r[3].equals("WidgetCreateAction"));
        p("w.executor.started_date", r[4]);
        p("w.executor.completion_date", r[5]);
        p("w.executor.model_id_is_the_model_id", r[6].equals(created.id.getValue().toString()));
        p("w.executor.model_type_is_the_model_type", r[7].equals("Widget"));
        p("w.executor.event_type_is_the_event_type", r[8].equals("WidgetCreatedEvent"));
        p("w.executor.event_date", r[9]);
        p("w.executor.delivered", r[10]);
        var payload = OM.readTree(r[11]);
        p(
                "w.executor.payload_model_id_is_the_model_id",
                payload.get("modelId").toString().equals("\"" + created.id.getValue() + "\""));
        p("w.executor.payload_model_name_is_the_model_type", payload.get("modelName").toString().equals("\"Widget\""));
        p("w.executor.returned_model_events", created.events.size());

        // W2: an action that changes nothing writes one row with no event.
        clean();
        executor.execute(tester, NoOpAction.class, new NoOpAction.Params("nothing"));
        p(
                "w.noop.rows",
                rows(
                        cp0,
                        "SELECT count(*), " + bool("min(model_id) IS NULL") + ", " + bool("min(event_type) IS NULL")
                                + " FROM " + EV));

        // W3: one action on two shards: one action id.
        clean();
        executor.execute(
                tester,
                TwoShardCreateAction.class,
                new TwoShardCreateAction.Params("both"),
                io.ekbatan.core.action.ExecutionConfiguration.Builder.executionConfiguration()
                        .allowCrossShard(true)
                        .build());
        var a0 = rows(cp0, "SELECT action_id FROM " + EV);
        var a1 = rows(cp1, "SELECT action_id FROM " + EV);
        p("w.cross_shard.rows", a0.size() + "," + a1.size());
        p("w.cross_shard.one_action_id", a0.equals(a1));

        // W8: a model an action returned, handed to the next action.
        clean();
        Widget start = executor.execute(
                tester,
                io.ekbatan.test.local_event_handler.widget.action.WidgetCreateAction.class,
                new io.ekbatan.test.local_event_handler.widget.action.WidgetCreateAction.Params(S0, "w8", "red"));
        recolor.handed = start;
        Widget recolored = executor.execute(tester, WidgetRecolorAction.class, new WidgetRecolorAction.Params("green"));
        p("w.reuse.first_returned_events", recolored.events.size());
        exec(cp0, "DELETE FROM " + EV);
        rename.handed = recolored;
        Widget renamed = executor.execute(tester, WidgetRenameAction.class, new WidgetRenameAction.Params("renamed"));
        var written = rows(cp0, "SELECT event_type FROM " + EV + " ORDER BY event_type");
        var roles = new ArrayList<String>();
        for (var t : written) {
            roles.add(
                    switch (t) {
                        case "WidgetCreatedEvent" -> "created";
                        case "WidgetRecoloredEvent" -> "first";
                        case "WidgetRenamedEvent" -> "second";
                        default -> t;
                    });
        }
        Collections.sort(roles);
        p("w.reuse.second_action_rows", roles);
        p("w.reuse.second_returned_events", renamed.events.size());
    }

    // ------------------------------------------------------------------ fan-out and a happy path (C1, C2, C5)

    void f_fanout_and_happy_path() throws Exception {
        var clock = new MutableClock(T0);
        var email = new Rec<>("email", WidgetCreatedEvent.class, "ok");
        var indexer = new Rec<>("indexer", WidgetCreatedEvent.class, "ok");
        var hr = eventHandlerRegistry().withHandler(email).withHandler(indexer).build();

        event(S0, 1, "WidgetCreatedEvent", T0.minusSeconds(300), widgetPayload(1, ""));
        event(S0, 2, "WidgetCreatedEvent", T0.minusSeconds(600), widgetPayload(2, ""));
        event(S0, 3, "NoteCreatedEvent", T0.minusSeconds(420), notePayload(3));
        event(S0, 4, null, T0.minusSeconds(60), null);
        event(S1, 5, "WidgetCreatedEvent", T0.minusSeconds(180), widgetPayload(5, ""));
        event(S0, 6, "WidgetCreatedEvent", T0.minusSeconds(200), widgetPayload(6, ",\"extra\":1"));

        var fj = fanout(reg, hr, clock, 200);
        p("f.round1.any", fj.drainOneRound());
        for (var s : List.of(S0, S1)) {
            for (var r : rows(cpOf(s), "SELECT id, " + bool("delivered") + " FROM " + EV + " ORDER BY id")) {
                var parts = r.split(" \\| ");
                p("f.delivered." + lbl(parts[0]), parts[1]);
            }
        }
        dumpNotifs("f.s0", S0);
        dumpNotifs("f.s1", S1);
        // copied columns: each notification against its event, column by column
        var mismatch = 0;
        for (var col : List.of(
                "namespace",
                "action_id",
                "action_name",
                "started_date",
                "completion_date",
                "model_id",
                "model_type",
                "event_type",
                "event_date")) {
            mismatch += Integer.parseInt(one(
                    cp0,
                    "SELECT count(*) FROM " + NT + " n JOIN " + EV + " e ON e.id = n.event_id WHERE NOT (n." + col
                            + " = e." + col + ")"));
        }
        for (var col : List.of("action_params", "payload")) {
            for (var r : rows(cp0, "SELECT " + jsonText("n." + col) + ", " + jsonText("e." + col) + " FROM " + NT + " n JOIN "
                    + EV + " e ON e.id = n.event_id")) {
                var parts = r.split(" \\| ");
                if (!OM.readTree(parts[0]).equals(OM.readTree(parts[1]))) mismatch++;
            }
        }
        p("f.copied_mismatch", mismatch);

        p("f.round2.any", fj.drainOneRound());
        exec(cp0, "UPDATE " + EV + " SET delivered = FALSE WHERE id = '" + id(1) + "'");
        p("f.refanout.outcome", err(() -> p("f.refanout.any", fj.drainOneRound())));
        p("f.refanout.count", one(cp0, "SELECT count(*) FROM " + NT));
        p("f.refanout.e1_delivered", one(cp0, "SELECT " + bool("delivered") + " FROM " + EV + " WHERE id = '" + id(1) + "'"));

        // handling
        clock.now = T0;
        var hj = handling(hr, clock);
        p("f.handle1.any", hj.drainOneRound());
        dumpNotifs("f.after.s0", S0);
        dumpNotifs("f.after.s1", S1);
        for (var h : List.of(email, indexer)) {
            var lines = new ArrayList<String>();
            for (var e : h.received) {
                lines.add(lbl(e.eventId.toString()) + "/" + e.modelId + "/" + e.modelType + "/" + e.event.name + "/"
                        + e.event.color + "/" + e.namespace + "/" + e.actionId.toString().substring(24) + "/"
                        + e.actionName + "/" + e.actionParams + "/" + F.format(e.eventDate) + "/"
                        + F.format(e.startedDate) + "/" + F.format(e.completionDate));
            }
            Collections.sort(lines);
            p("f.received." + h.name, lines);
        }
        p("f.handle2.any", hj.drainOneRound());

        // a handler registered after its events exist
        var audit = new Rec<>("note-audit", NoteCreatedEvent.class, "ok");
        var hr2 = eventHandlerRegistry()
                .withHandler(email)
                .withHandler(indexer)
                .withHandler(audit)
                .build();
        p("f.late.any", fanout(reg, hr2, clock, 200).drainOneRound());
        p("f.late.e3_delivered", one(cp0, "SELECT " + bool("delivered") + " FROM " + EV + " WHERE id = '" + id(3) + "'"));
        p("f.late.e3_row", state(S0, 3, "note-audit"));
        p(
                "f.late.e4_sentinel_delivered",
                one(cp0, "SELECT " + bool("delivered") + " FROM " + EV + " WHERE id = '" + id(4) + "'"));
        handling(hr2, clock).drainOneRound();
        p(
                "f.late.audit_received",
                audit.received.stream().map(e -> e.event.widgetId + "/" + e.event.text).toList());
    }

    // ------------------------------------------------------------------ duplicates (C2)

    void d_duplicates() throws Exception {
        var clock = new MutableClock(T0);
        var hr = eventHandlerRegistry()
                .withHandler(new Rec<>("email", WidgetCreatedEvent.class, "ok"))
                .build();
        // a notification for event 1 exists already; event 1 is undelivered again
        event(S0, 1, "WidgetCreatedEvent", T0, widgetPayload(1, ""));
        event(S0, 2, "WidgetCreatedEvent", T0, widgetPayload(2, ""));
        exec(cp0, notifSql(1, 1, "email", T0, T0));
        p("d.existing.outcome", err(() -> p("d.existing.any", fanout(reg, hr, clock, 200).drainOneRound())));
        p("d.existing.count", one(cp0, "SELECT count(*) FROM " + NT));
        p("d.existing.undelivered", one(cp0, "SELECT count(*) FROM " + EV + " WHERE NOT (delivered)"));
        // two fan-outs at once over the same events
        clean();
        for (int i = 1; i <= 50; i++) event(S0, i, "WidgetCreatedEvent", T0, widgetPayload(i, ""));
        var one = fanout(reg, hr, clock, 200);
        var two = fanout(reg, hr, clock, 200);
        // Either may fail (InnoDB can pick one as a deadlock victim); the next round finishes.
        var f1 = CompletableFuture.supplyAsync(() -> err(one::drainOneRound));
        var f2 = CompletableFuture.supplyAsync(() -> err(two::drainOneRound));
        f1.get();
        f2.get();
        p("d.concurrent.then_one_more_round", err(one::drainOneRound));
        p("d.concurrent.count", one(cp0, "SELECT count(*) FROM " + NT));
        p("d.concurrent.undelivered", one(cp0, "SELECT count(*) FROM " + EV + " WHERE NOT (delivered)"));
        p(
                "java_only.d.insert_sql",
                DSL.using(sqlDialect())
                        .insertInto(DSL.table(DSL.name("eventlog", "event_notifications")))
                        .columns(DSL.field(DSL.name("id")))
                        .values((Object) "x")
                        .onConflictDoNothing()
                        .getSQL());
        p(
                "java_only.d.json_bind_sql",
                DSL.using(sqlDialect())
                        .insertInto(DSL.table(DSL.name("eventlog", "events")))
                        .columns(DSL.field(DSL.name("payload"), org.jooq.impl.SQLDataType.JSON))
                        .values(org.jooq.JSON.valueOf("{\"a\":1}"))
                        .getSQL());
    }

    // ------------------------------------------------------------------ backoff (C6)

    void b_backoff_schedule() throws Exception {
        var clock = new MutableClock(T0);
        var failing = new Rec<>("failing", WidgetCreatedEvent.class, "fail");
        var hr = eventHandlerRegistry().withHandler(failing).build();
        event(S0, 1, "WidgetCreatedEvent", T0, widgetPayload(1, ""));
        fanout(reg, hr, clock, 200).drainOneRound();
        p("b.initial", state(S0, 1, "failing"));
        var hj = handling(hr, clock);
        for (int step = 1; step <= 8; step++) {
            var nextRetry = at(state(S0, 1, "failing").split(" \\| ")[2]);
            if (nextRetry.isBefore(T0)) nextRetry = T0;
            clock.now = nextRetry.minusSeconds(1);
            p("b.step" + step + ".early_any", hj.drainOneRound());
            clock.now = nextRetry;
            p("b.step" + step + ".any", hj.drainOneRound());
            var st = state(S0, 1, "failing").split(" \\| ");
            p(
                    "b.step" + step,
                    st[0] + " attempts=" + st[1] + " delay=" + Duration.between(clock.now, at(st[2])).toSeconds()
                            + "s updated=" + st[3]);
        }
        p("b.calls", failing.received.size());
    }

    // ------------------------------------------------------------------ expiry (C7, C8)

    void x_expiry() throws Exception {
        var retention = Duration.ofMinutes(10);
        var cap = Duration.ofMinutes(5);
        var clock = new MutableClock(T0);
        var failing = new Rec<>("failing", WidgetCreatedEvent.class, "fail");
        var hr = eventHandlerRegistry().withHandler(failing).build();
        event(S0, 1, "WidgetCreatedEvent", T0, widgetPayload(1, ""));
        fanout(reg, hr, clock, 200).drainOneRound();
        var hj = handling(reg, hr, clock, 100, retention, cap);
        for (int step = 1; step <= 8; step++) {
            var st0 = state(S0, 1, "failing").split(" \\| ");
            if (st0[0].equals("EXPIRED")) break;
            var nextRetry = at(st0[2]);
            if (nextRetry.isBefore(T0)) nextRetry = T0;
            clock.now = nextRetry;
            hj.drainOneRound();
            var st = state(S0, 1, "failing").split(" \\| ");
            p(
                    "x.step" + step,
                    "at=+" + Duration.between(T0, clock.now).toSeconds() + "s " + st[0] + " attempts=" + st[1]
                            + " next=+" + Duration.between(T0, at(st[2])).toSeconds() + "s calls="
                            + failing.received.size());
        }

        // boundary: expiry before the call at exactly event_date + retention
        clean();
        var ok = new Rec<>("ok", WidgetCreatedEvent.class, "ok");
        var hr2 = eventHandlerRegistry().withHandler(ok).build();
        event(S0, 11, "WidgetCreatedEvent", T0.minus(retention), widgetPayload(11, ""));
        event(S0, 12, "WidgetCreatedEvent", T0.minus(retention).minusSeconds(1), widgetPayload(12, ""));
        event(S0, 13, "WidgetCreatedEvent", T0.minus(retention).plusSeconds(1), widgetPayload(13, ""));
        clock.now = T0;
        fanout(reg, hr2, clock, 200).drainOneRound();
        handling(reg, hr2, clock, 100, retention, cap).drainOneRound();
        p("x.boundary.exact", state(S0, 11, "ok"));
        p("x.boundary.one_second_older", state(S0, 12, "ok"));
        p("x.boundary.one_second_younger", state(S0, 13, "ok"));
        p("x.boundary.calls", ok.received.stream().map(e -> e.modelId).sorted().toList());

        // a failure close to the deadline: the next retry would land past it
        clean();
        var f2 = new Rec<>("failing", WidgetCreatedEvent.class, "fail");
        var hr3 = eventHandlerRegistry().withHandler(f2).build();
        event(S0, 21, "WidgetCreatedEvent", T0.minusSeconds(590), widgetPayload(21, ""));
        clock.now = T0;
        fanout(reg, hr3, clock, 200).drainOneRound();
        handling(reg, hr3, clock, 100, retention, cap).drainOneRound();
        p("x.near_deadline.first_failure", state(S0, 21, "failing"));

        // the time after the handlers is the one written: a handler that moves the clock
        clean();
        var slowClock = new MutableClock(T0);
        var mover = new EventHandler<WidgetCreatedEvent>() {
            @Override
            public String name() {
                return "mover";
            }

            @Override
            public Class<WidgetCreatedEvent> eventType() {
                return WidgetCreatedEvent.class;
            }

            @Override
            public void handle(EventEnvelope<WidgetCreatedEvent> envelope) {
                slowClock.now = slowClock.now.plusSeconds(100);
                throw new RuntimeException("moved");
            }
        };
        var hr4 = eventHandlerRegistry().withHandler(mover).build();
        event(S0, 31, "WidgetCreatedEvent", T0.minusSeconds(500), widgetPayload(31, ""));
        fanout(reg, hr4, slowClock, 200).drainOneRound();
        handling(reg, hr4, slowClock, 100, retention, cap).drainOneRound();
        p("x.clock_after_handlers.row", state(S0, 31, "mover"));
    }

    // ------------------------------------------------------------------ errors, missing handler, aliases (C10, C11)

    void e_errors_missing_alias() throws Exception {
        var clock = new MutableClock(T0);
        var ok = new Rec<>("ok", WidgetCreatedEvent.class, "ok");
        var error = new Rec<>("error", WidgetCreatedEvent.class, "error");
        var fail = new Rec<>("fail", WidgetCreatedEvent.class, "fail");
        var ghost = new Rec<>("ghost", WidgetCreatedEvent.class, "ok");
        var hr = eventHandlerRegistry()
                .withHandler(ok)
                .withHandler(error)
                .withHandler(fail)
                .withHandler(ghost)
                .build();
        event(S0, 1, "WidgetCreatedEvent", T0, widgetPayload(1, ""));
        fanout(reg, hr, clock, 200).drainOneRound();
        var without = eventHandlerRegistry()
                .withHandler(ok)
                .withHandler(error)
                .withHandler(fail)
                .build();
        var hj = handling(without, clock);
        p("e.round1.any", hj.drainOneRound());
        for (var h : List.of("ok", "error", "fail", "ghost")) p("e.round1." + h, state(S0, 1, h));
        clock.now = T0.plusSeconds(30);
        hj.drainOneRound();
        for (var h : List.of("ok", "error", "fail", "ghost")) p("e.round2." + h, state(S0, 1, h));
        clock.now = T0.plusSeconds(90);
        hj.drainOneRound();
        p("e.round3.ghost", state(S0, 1, "ghost"));
        p("e.calls", ok.received.size() + "/" + error.received.size() + "/" + fail.received.size());

        // alias: queued under the old name, drained by the renamed handler
        clean();
        clock.now = T0;
        var oldH = new Rec<>("old-name", NoteCreatedEvent.class, "ok");
        event(S0, 2, "NoteCreatedEvent", T0, notePayload(2));
        fanout(reg, eventHandlerRegistry().withHandler(oldH).build(), clock, 200).drainOneRound();
        var renamed = new Rec<>("new-name", NoteCreatedEvent.class, "ok", Set.of("old-name"));
        var hr2 = eventHandlerRegistry().withHandler(renamed).build();
        handling(hr2, clock).drainOneRound();
        p("e.alias.old_row", state(S0, 2, "old-name"));
        p("e.alias.calls", renamed.received.size());
        event(S0, 3, "NoteCreatedEvent", T0, notePayload(3));
        fanout(reg, hr2, clock, 200).drainOneRound();
        p("e.alias.new_rows", rows(cp0, "SELECT handler_name FROM " + NT + " WHERE event_id = '" + id(3) + "'"));
    }

    // ------------------------------------------------------------------ outcome writes, each on its own (C9)

    void t_outcome_writes() throws Exception {
        switch (dialect()) {
            case "pg" -> {
                exec(
                        cp0,
                        "CREATE OR REPLACE FUNCTION refuse_failed() RETURNS trigger AS $$ BEGIN IF NEW.state = 'FAILED'"
                                + " THEN RAISE EXCEPTION 'no FAILED allowed'; END IF; RETURN NEW; END $$ LANGUAGE plpgsql");
                exec(cp0, "CREATE TRIGGER refuse_failed BEFORE UPDATE ON " + NT
                        + " FOR EACH ROW EXECUTE FUNCTION refuse_failed()");
            }
            default -> exec(
                    cp0,
                    "CREATE TRIGGER eventlog.refuse_failed BEFORE UPDATE ON " + NT
                            + " FOR EACH ROW BEGIN IF NEW.state = 'FAILED' THEN SIGNAL SQLSTATE '45000' SET"
                            + " MESSAGE_TEXT = 'no FAILED allowed'; END IF; END");
        }
        var clock = new MutableClock(T0);
        var ok = new Rec<>("ok", WidgetCreatedEvent.class, "ok");
        var fail = new Rec<>("fail", WidgetCreatedEvent.class, "fail");
        var hr = eventHandlerRegistry().withHandler(ok).withHandler(fail).build();
        event(S0, 3, "WidgetCreatedEvent", T0, widgetPayload(3, ""));
        fanout(reg, hr, clock, 200).drainOneRound();
        var threw = "false";
        try {
            handling(hr, clock).drainOneRound();
        } catch (Throwable t) {
            threw = "true";
        }
        p("t.outcome_write_failed.threw", threw);
        p("t.outcome_write_failed.ok_row", state(S0, 3, "ok").split(" \\| ")[0]);
        p("t.outcome_write_failed.fail_row", state(S0, 3, "fail").split(" \\| ")[0]);
        try {
            handling(hr, clock).drainOneRound();
        } catch (Throwable ignored) {
        }
        p("t.outcome_write_failed.ok_calls_after_two_rounds", ok.received.size());
        exec(cp0, dialect().equals("pg") ? "DROP TRIGGER refuse_failed ON " + NT : "DROP TRIGGER eventlog.refuse_failed");
    }

    // ------------------------------------------------------------------ the replica (C3)

    void r_replica() throws Exception {
        var clock = new MutableClock(T0);
        var ok = new Rec<>("ok", WidgetCreatedEvent.class, "ok");
        var hr = eventHandlerRegistry().withHandler(ok).build();
        // the primary has the event; the replica (a separate, empty database) does not
        event(S0, 1, "WidgetCreatedEvent", T0, widgetPayload(1, ""));
        p("r.fanout.any", fanout(replicaReg, hr, clock, 200).drainOneRound());
        p("r.fanout.primary_notifications", one(cp0, "SELECT count(*) FROM " + NT));
        // the replica has an undelivered event the primary does not have
        exec(cpReplica, eventSql(2, "WidgetCreatedEvent", T0, widgetPayload(2, "")));
        p("r.fanout_from_replica.any", err(() -> p("r.fanout_from_replica.result", fanout(replicaReg, hr, clock, 200).drainOneRound())));
        p("r.fanout_from_replica.primary_notifications", rows(cp0, "SELECT event_id FROM " + NT + " ORDER BY event_id"));
        // a due notification on the primary only
        exec(cp0, "DELETE FROM " + NT);
        exec(cp0, notifSql(1, 1, "ok", T0, T0));
        p(
                "r.handling.any",
                handling(replicaReg, hr, clock, 100, Duration.ofDays(7), Duration.ofMinutes(5)).drainOneRound());
        p("r.handling.calls", ok.received.size());
    }

    // ------------------------------------------------------------------ batches, parallel handlers, order (C12, C16)

    void c_batches_concurrency_order() throws Exception {
        var clock = new MutableClock(T0);
        var ok = new Rec<>("ok", WidgetCreatedEvent.class, "ok");
        var hr = eventHandlerRegistry().withHandler(ok).build();
        for (int i = 1; i <= 250; i++) {
            event(S0, i, "WidgetCreatedEvent", T0.minusSeconds(1000 - i), widgetPayload(i, ""));
        }
        // default-built jobs: no batch size given
        var fj = eventFanoutJob().databaseRegistry(reg).eventHandlerRegistry(hr).clock(clock).build();
        fj.drainOneRound();
        p("c.default_fanout_batch", one(cp0, "SELECT count(*) FROM " + EV + " WHERE delivered"));
        p(
                "c.fanout_took_oldest",
                one(
                        cp0,
                        "SELECT " + bool("max(event_date) < (SELECT min(event_date) FROM " + EV + " WHERE NOT (delivered))")
                                + " FROM " + EV + " WHERE delivered"));
        var hj = eventHandlingJob()
                .databaseRegistry(reg)
                .eventHandlerRegistry(hr)
                .objectMapper(OM)
                .clock(clock)
                .build();
        hj.drainOneRound();
        p("c.default_handling_batch", one(cp0, "SELECT count(*) FROM " + NT + " WHERE state = 'SUCCEEDED'"));

        // parallel: 3 on shard 0, 2 on shard 1, a slow (blocking) handler
        clean();
        CURRENT.set(0);
        MAX.set(0);
        var slow = new Rec<>("slow", WidgetCreatedEvent.class, "slow");
        var hrSlow = eventHandlerRegistry().withHandler(slow).build();
        for (int i = 1; i <= 3; i++) event(S0, i, "WidgetCreatedEvent", T0, widgetPayload(i, ""));
        for (int i = 4; i <= 5; i++) event(S1, i, "WidgetCreatedEvent", T0, widgetPayload(i, ""));
        fanout(reg, hrSlow, clock, 200).drainOneRound();
        handling(hrSlow, clock).drainOneRound();
        p("c.max_concurrent_handlers", MAX.get());
        p("c.slow_calls", slow.received.size());

        // order: an older event that commits after a newer one was already fanned out
        clean();
        var rec = new Rec<>("rec", WidgetCreatedEvent.class, "ok");
        var hrRec = eventHandlerRegistry().withHandler(rec).build();
        event(S0, 1, "WidgetCreatedEvent", T0.minusSeconds(300), widgetPayload(1, ""));
        clock.now = T0;
        fanout(reg, hrRec, clock, 200).drainOneRound();
        event(S0, 2, "WidgetCreatedEvent", T0.minusSeconds(600), widgetPayload(2, ""));
        clock.now = T0.plusSeconds(60);
        fanout(reg, hrRec, clock, 200).drainOneRound();
        dumpNotifs("c.order", S0);
        clock.now = T0.plusSeconds(120);
        var oneAtATime = handling(reg, hrRec, clock, 1, Duration.ofDays(7), Duration.ofMinutes(5));
        oneAtATime.drainOneRound();
        oneAtATime.drainOneRound();
        p("c.order.handled", rec.order);

        // an event dated in the future of the clock
        clean();
        var fut = new Rec<>("fut", WidgetCreatedEvent.class, "ok");
        var hrFut = eventHandlerRegistry().withHandler(fut).build();
        event(S0, 9, "WidgetCreatedEvent", T0.plusSeconds(3600), widgetPayload(9, ""));
        clock.now = T0;
        fanout(reg, hrFut, clock, 200).drainOneRound();
        handling(hrFut, clock).drainOneRound();
        p("c.future_event.row", state(S0, 9, "fut"));
        p("c.future_event.calls", fut.received.size());
    }

    // ------------------------------------------------------------------ jobs (C16)

    void j_jobs() throws Exception {
        var clock = new MutableClock(T0);
        var hr = eventHandlerRegistry()
                .withHandler(new Rec<>("ok", WidgetCreatedEvent.class, "ok"))
                .build();
        var fj = eventFanoutJob().databaseRegistry(reg).eventHandlerRegistry(hr).clock(clock).build();
        var hj = eventHandlingJob()
                .databaseRegistry(reg)
                .eventHandlerRegistry(hr)
                .objectMapper(OM)
                .clock(clock)
                .build();
        p("j.fanout.name", fj.name());
        p("j.handling.name", hj.name());
        p("j.fanout.schedule", fj.schedule());
        p("j.handling.schedule", hj.schedule());
        p("j.empty_registry_fanout.any", fanout(reg, eventHandlerRegistry().build(), clock, 200).drainOneRound());
    }

    // ------------------------------------------------------------------ logs and metrics (C13, C14)

    void scenario(String name, ThrowingRunnable body) throws Exception {
        SCEN = name;
        p(name + ".outcome", err(body));
        Thread.sleep(100);
        var lines = new ArrayList<String>();
        for (var r : RECORDS) {
            if (!r[0].equals(name)) continue;
            lines.add(r[1] + " " + r[2].replace("\n", "\\n"));
        }
        Collections.sort(lines);
        for (int i = 0; i < lines.size(); i++) p(name + ".log." + i, lines.get(i));
    }

    void dumpMetrics() {
        var all = new TreeMap<String, String>();
        for (MetricData m : METRICS.collectAllMetrics()) {
            if (!m.getName().startsWith("ekbatan.events")) continue;
            var head = "scope=" + m.getInstrumentationScopeInfo().getName() + " type=" + m.getType() + " unit="
                    + m.getUnit() + " desc=" + m.getDescription();
            switch (m.getType()) {
                case LONG_SUM -> {
                    var d = m.getLongSumData();
                    head += " monotonic=" + d.isMonotonic();
                    for (var pt : d.getPoints()) {
                        var a = new TreeMap<String, String>();
                        pt.getAttributes().forEach((k, v) -> a.put(k.getKey(), String.valueOf(v)));
                        all.put(m.getName() + " " + a, "value=" + pt.getValue());
                    }
                }
                case HISTOGRAM -> {
                    var d = m.getHistogramData();
                    for (var pt : d.getPoints()) {
                        var a = new TreeMap<String, String>();
                        pt.getAttributes().forEach((k, v) -> a.put(k.getKey(), String.valueOf(v)));
                        all.put(m.getName() + " " + a, "count=" + pt.getCount() + " boundaries=" + pt.getBoundaries().size());
                    }
                }
                default -> head += " (other)";
            }
            all.put(m.getName() + " (instrument)", head);
        }
        all.forEach((k, v) -> p("metric." + k, v));
    }

    void n_logs_and_metrics() throws Exception {
        METRICS.collectAllMetrics();
        var clock = new MutableClock(T0);
        var hr = eventHandlerRegistry()
                .withHandler(new Rec<>("ok-handler", WidgetCreatedEvent.class, "ok"))
                .withHandler(new Rec<>("fail-handler", WidgetCreatedEvent.class, "fail"))
                .withHandler(new Rec<>("error-handler", WidgetCreatedEvent.class, "error"))
                .build();
        var fj = fanout(reg, hr, clock, 200);
        var hj = handling(reg, hr, clock, 100, Duration.ofDays(1), Duration.ofMinutes(5));
        scenario("n.e1_fanout", () -> {
            event(S0, 1, "WidgetCreatedEvent", T0, widgetPayload(1, ""));
            event(S0, 2, "WidgetCreatedEvent", T0, widgetPayload(2, ""));
            fj.drainOneRound();
        });
        scenario("n.e2_handle_round", hj::drainOneRound);
        scenario("n.e3_expired_preflight", () -> {
            exec(cp0, "DELETE FROM " + NT);
            exec(cp0, notifSql(1, 1, "ok-handler", T0, T0.minus(Duration.ofDays(2))));
            exec(cp0, notifSql(2, 2, "ok-handler", T0, T0.minus(Duration.ofDays(2))));
            hj.drainOneRound();
        });
        scenario("n.e4_expired_postfailure", () -> {
            exec(cp0, "DELETE FROM " + NT);
            exec(cp0, notifSql(3, 3, "fail-handler", T0, T0.minus(Duration.ofDays(1)).plusSeconds(1)));
            hj.drainOneRound();
        });
        scenario("n.e5_missing_handler", () -> {
            exec(cp0, "DELETE FROM " + NT);
            exec(cp0, notifSql(4, 4, "ghost-handler", T0, T0));
            hj.drainOneRound();
        });
        dumpMetrics();
    }
}
