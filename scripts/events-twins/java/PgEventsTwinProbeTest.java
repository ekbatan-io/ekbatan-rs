package io.ekbatan.test.events_twins;

import io.ekbatan.core.repository.AbstractRepository;
import io.ekbatan.core.shard.DatabaseRegistry;
import io.ekbatan.flyway.FlywayMigrator;
import io.ekbatan.test.local_event_handler.widget.models.Widget;
import io.ekbatan.test.local_event_handler_pg.widget.repository.WidgetRepository;
import java.sql.DriverManager;
import java.util.UUID;
import org.jooq.SQLDialect;
import org.testcontainers.postgresql.PostgreSQLContainer;

/** The events twin check on PostgreSQL: shard 0, shard 1 and shard 0's replica are databases of one server. */
class PgEventsTwinProbeTest extends EventsTwinProbe {

    static final PostgreSQLContainer DB = new PostgreSQLContainer("postgres:17-alpine")
            .withDatabaseName("shard_0")
            .withUsername("test")
            .withPassword("test")
            .withEnv("TZ", "UTC");

    static String[] URLS;

    static {
        DB.start();
        try (var root = DriverManager.getConnection(
                        DB.getJdbcUrl().replace("/shard_0", "/postgres"), DB.getUsername(), DB.getPassword());
                var st = root.createStatement()) {
            st.execute("CREATE DATABASE shard_1");
            st.execute("CREATE DATABASE replica_0");
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
        var u0 = DB.getJdbcUrl();
        URLS = new String[] {u0, u0.replace("/shard_0", "/shard_1"), u0.replace("/shard_0", "/replica_0")};
        for (var u : URLS) FlywayMigrator.migrate(u, DB.getUsername(), DB.getPassword());
    }

    @Override
    protected String dialect() {
        return "pg";
    }

    @Override
    protected SQLDialect sqlDialect() {
        return SQLDialect.POSTGRES;
    }

    @Override
    protected String[] urls() {
        return URLS;
    }

    @Override
    protected String user() {
        return DB.getUsername();
    }

    @Override
    protected String password() {
        return DB.getPassword();
    }

    @Override
    protected AbstractRepository<Widget, ?, ?, UUID> widgetRepository(DatabaseRegistry registry) {
        return new WidgetRepository(registry);
    }
}
