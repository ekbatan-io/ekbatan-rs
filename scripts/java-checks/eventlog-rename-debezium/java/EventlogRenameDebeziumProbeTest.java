package io.ekbatan.test.event_pipeline.protobuf_smt;

import static io.ekbatan.core.action.ActionExecutor.Builder.actionExecutor;
import static io.ekbatan.core.action.ActionRegistry.Builder.actionRegistry;
import static io.ekbatan.core.config.DataSourceConfig.Builder.dataSourceConfig;
import static io.ekbatan.core.persistence.ConnectionProvider.hikariConnectionProvider;
import static io.ekbatan.core.repository.RepositoryRegistry.Builder.repositoryRegistry;
import static io.ekbatan.core.shard.DatabaseRegistry.Builder.databaseRegistry;
import static org.assertj.core.api.Assertions.assertThat;

import com.example.finance.proto.WalletCreatedEvent;
import io.debezium.testing.testcontainers.ConnectorConfiguration;
import io.debezium.testing.testcontainers.DebeziumContainer;
import io.ekbatan.core.persistence.TransactionManager;
import io.ekbatan.events.streaming.actionevent.protobuf.ActionEvent;
import io.ekbatan.flyway.FlywayMigrator;
import io.ekbatan.test.event_pipeline.common.wallet.action.WalletCreateAction;
import io.ekbatan.test.event_pipeline.common.wallet.action.WalletDepositMoneyAction;
import io.ekbatan.test.event_pipeline.common.wallet.models.Wallet;
import io.ekbatan.test.event_pipeline.common.wallet.repository.WalletRepository;
import io.ekbatan.test.event_pipeline.protobuf_smt.streaming.ProtobufRetryingEventConsumer;
import java.nio.file.Path;
import java.sql.DriverManager;
import java.time.Clock;
import java.util.Map;
import org.apache.kafka.clients.admin.AdminClient;
import org.apache.kafka.clients.admin.AdminClientConfig;
import org.jooq.SQLDialect;
import org.junit.jupiter.api.Test;
import org.testcontainers.containers.Network;
import org.testcontainers.kafka.KafkaContainer;
import org.testcontainers.lifecycle.Startables;
import org.testcontainers.postgresql.PostgreSQLContainer;
import org.testcontainers.utility.DockerImageName;
import org.testcontainers.utility.MountableFile;
import tools.jackson.databind.ObjectMapper;

/**
 * Item 19 of the open items: one real run with the event schema renamed to orders_eventlog.
 * PostgreSQL and Kafka come from mirror.gcr.io; Debezium Connect from quay.io (mirror.gcr.io only
 * copies Docker Hub, where Debezium stopped at 3.0.0.Final). The connector's include lists are
 * exactly the ones docs/events/event-streaming.md gives for a renamed schema, the transform is
 * Ekbatan's OutboxToProtobufTransform, and the events are written by Ekbatan's own executor.
 * Prints PROBE lines; added to a throwaway clone by ekbatan-rs scripts/java-checks/eventlog-rename-debezium/run.sh.
 */
class EventlogRenameDebeziumProbeTest {

    private static final String NAMESPACE = "com.example.finance";
    private static final String SCHEMA = "orders_eventlog";
    private static final String DOCUMENTED_TOPIC = "dbserver1." + SCHEMA + ".events";

    @Test
    void events_reach_the_documented_topic_with_the_schema_renamed() throws Exception {
        var smtJar = Path.of(System.getProperty("smt.plugin.jar"));
        var payloads = Path.of(System.getProperty("smt.payload.descriptors"));
        var actionEventDescriptor = Path.of(System.getProperty("smt.action.event.descriptor"));
        var network = Network.newNetwork();
        try (var pg = new PostgreSQLContainer(DockerImageName.parse("mirror.gcr.io/postgres:16")
                                .asCompatibleSubstituteFor("postgres"))
                        .withDatabaseName("testdb")
                        .withUsername("test")
                        .withPassword("test")
                        .withEnv("TZ", "UTC")
                        .withCommand("postgres", "-c", "fsync=off", "-c", "wal_level=logical")
                        .withNetwork(network)
                        .withNetworkAliases("postgres");
                var kafka = new KafkaContainer(DockerImageName.parse("mirror.gcr.io/apache/kafka:4.2.0")
                                .asCompatibleSubstituteFor("apache/kafka"))
                        .withNetwork(network)
                        .withNetworkAliases("kafka")
                        .withListener("kafka:19092");
                var debezium = new DebeziumContainer("quay.io/debezium/connect:3.7.0.Final")
                        .withNetwork(network)
                        .withEnv("BOOTSTRAP_SERVERS", "kafka:19092")
                        .withCopyFileToContainer(
                                MountableFile.forHostPath(smtJar),
                                "/kafka/connect/ekbatan-smt-protobuf/" + smtJar.getFileName())
                        .withCopyFileToContainer(
                                MountableFile.forHostPath(actionEventDescriptor),
                                "/opt/ekbatan-descriptors/ActionEvent.desc")
                        .withCopyFileToContainer(
                                MountableFile.forHostPath(payloads), "/opt/ekbatan-descriptors/payloads.desc")
                        .dependsOn(kafka)) {
            Startables.deepStart(pg, kafka, debezium).join();
            System.out.println("PROBE images: " + pg.getDockerImageName() + ", " + kafka.getDockerImageName() + ", "
                    + debezium.getDockerImageName());

            // The event tables in a schema named orders_eventlog: the same migrations, schema renamed
            FlywayMigrator.migrate(pg.getJdbcUrl(), pg.getUsername(), pg.getPassword());
            try (var c = DriverManager.getConnection(pg.getJdbcUrl(), pg.getUsername(), pg.getPassword());
                    var st = c.createStatement()) {
                st.execute("ALTER SCHEMA eventlog RENAME TO " + SCHEMA);
            }

            var ds = dataSourceConfig()
                    .jdbcUrl(pg.getJdbcUrl())
                    .username(pg.getUsername())
                    .password(pg.getPassword())
                    .maximumPoolSize(4)
                    .build();
            var provider = hikariConnectionProvider(ds);
            var registry = databaseRegistry()
                    .withDatabase(new TransactionManager(provider, provider, SQLDialect.POSTGRES))
                    .withEventlogSchema(SCHEMA)
                    .build();
            var walletRepo = new WalletRepository(registry);
            var executor = actionExecutor()
                    .namespace(NAMESPACE)
                    .databaseRegistry(registry)
                    .objectMapper(new ObjectMapper())
                    .repositoryRegistry(repositoryRegistry()
                            .withModelRepository(Wallet.class, walletRepo)
                            .build())
                    .actionRegistry(actionRegistry()
                            .withAction(WalletCreateAction.class, new WalletCreateAction(Clock.systemUTC()))
                            .withAction(
                                    WalletDepositMoneyAction.class,
                                    new WalletDepositMoneyAction(Clock.systemUTC(), walletRepo))
                            .build())
                    .build();

            // The connector, with the include lists exactly as the docs give them
            var descriptors = "/opt/ekbatan-descriptors/payloads.desc";
            var connector = ConnectorConfiguration.forJdbcContainer(pg)
                    .with("topic.prefix", "dbserver1")
                    .with("schema.include.list", SCHEMA)
                    .with("table.include.list", SCHEMA + ".events")
                    .with("plugin.name", "pgoutput")
                    .with("value.converter", "org.apache.kafka.connect.converters.ByteArrayConverter")
                    .with("key.converter", "org.apache.kafka.connect.storage.StringConverter")
                    .with("transforms", "outbox")
                    .with(
                            "transforms.outbox.type",
                            "io.ekbatan.events.streaming.debeziumsmt.protobuf.OutboxToProtobufTransform")
                    .with(
                            "transforms.outbox.payload.descriptors",
                            NAMESPACE + ".proto.WalletCreatedEvent:" + descriptors + "," + NAMESPACE
                                    + ".proto.WalletMoneyDepositedEvent:" + descriptors)
                    .with("transforms.outbox.action.event.descriptor", "/opt/ekbatan-descriptors/ActionEvent.desc");
            debezium.registerConnector("orders-connector", connector);

            var consumer = new ProtobufRetryingEventConsumer(
                    kafka.getBootstrapServers(), DOCUMENTED_TOPIC, "item19", (ActionEvent e) -> {}, 3);
            consumer.start();

            executor.execute(
                    () -> "probe", WalletCreateAction.class, new WalletCreateAction.Params("Renamed Schema Wallet"));

            for (int i = 0; i < 300 && consumer.getHandled().isEmpty(); i++) {
                Thread.sleep(200);
            }
            consumer.close();

            int rows;
            try (var c = DriverManager.getConnection(pg.getJdbcUrl(), pg.getUsername(), pg.getPassword());
                    var st = c.createStatement();
                    var rs = st.executeQuery("SELECT count(*) FROM " + SCHEMA + ".events")) {
                rs.next();
                rows = rs.getInt(1);
            }
            System.out.println("PROBE rows in " + SCHEMA + ".events: " + rows);

            java.util.Set<String> topics;
            try (var admin = AdminClient.create(
                    Map.of(AdminClientConfig.BOOTSTRAP_SERVERS_CONFIG, kafka.getBootstrapServers()))) {
                topics = new java.util.TreeSet<>(admin.listTopics().names().get());
            }
            topics.removeIf(t -> t.startsWith("_") || t.startsWith("my_connect"));
            System.out.println("PROBE topics: " + topics);
            System.out.println("PROBE messages on " + DOCUMENTED_TOPIC + ": "
                    + consumer.getHandled().size());

            assertThat(consumer.getHandled()).hasSize(1);
            var actionEvent = consumer.getHandled().getFirst();
            var created = WalletCreatedEvent.parseFrom(actionEvent.getPayload());
            System.out.println("PROBE message: event_type=" + actionEvent.getEventType() + " namespace="
                    + actionEvent.getNamespace() + " name=" + created.getName());
            assertThat(actionEvent.getEventType()).isEqualTo("WalletCreatedEvent");
            assertThat(actionEvent.getNamespace()).isEqualTo(NAMESPACE);
            assertThat(created.getName()).isEqualTo("Renamed Schema Wallet");
            assertThat(topics).contains(DOCUMENTED_TOPIC).doesNotContain("dbserver1.eventlog.events");
        }
    }
}
