package io.ekbatan.test.events_twins;

import io.ekbatan.core.repository.AbstractRepository;
import io.ekbatan.core.shard.DatabaseRegistry;
import io.ekbatan.flyway.FlywayMigrator;
import io.ekbatan.test.local_event_handler.widget.models.Widget;
import io.ekbatan.test.local_event_handler_mariadb.widget.repository.WidgetRepository;
import io.ekbatan.testsupport.testcontainers.ClasspathTransferable;
import java.util.UUID;
import java.util.stream.Stream;
import org.jooq.SQLDialect;
import org.testcontainers.mariadb.MariaDBContainer;

/**
 * The events twin check on Mariadb: the eventlog schema has a fixed name, so shard 0, shard 1 and
 * shard 0's replica are three servers.
 */
class MariadbEventsTwinProbeTest extends EventsTwinProbe {

    static MariaDBContainer server() {
        return new MariaDBContainer("mariadb:11.8")
                .withDatabaseName("testdb")
                .withUsername("test")
                .withPassword("test")
                .withCopyToContainer(
                        ClasspathTransferable.of("mariadb_init.sql"), "/docker-entrypoint-initdb.d/mariadb_init.sql")
                .withEnv("TZ", "UTC");
    }

    static final MariaDBContainer[] DBS = {server(), server(), server()};
    static String[] URLS;

    static {
        Stream.of(DBS).parallel().forEach(MariaDBContainer::start);
        URLS = new String[3];
        for (int i = 0; i < 3; i++) {
            URLS[i] = DBS[i].getJdbcUrl();
            FlywayMigrator.migrate(URLS[i], DBS[i].getUsername(), DBS[i].getPassword());
        }
    }

    @Override
    protected String dialect() {
        return "mariadb";
    }

    @Override
    protected SQLDialect sqlDialect() {
        return SQLDialect.MARIADB;
    }

    @Override
    protected String[] urls() {
        return URLS;
    }

    @Override
    protected String user() {
        return "test";
    }

    @Override
    protected String password() {
        return "test";
    }

    @Override
    protected AbstractRepository<Widget, ?, ?, UUID> widgetRepository(DatabaseRegistry registry) {
        return new WidgetRepository(registry);
    }
}
