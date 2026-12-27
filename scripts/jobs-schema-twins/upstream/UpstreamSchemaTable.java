import com.github.kagkarlsson.scheduler.SchedulerClient;
import com.github.kagkarlsson.scheduler.task.helper.OneTimeTask;
import com.github.kagkarlsson.scheduler.task.helper.Tasks;
import java.sql.Connection;
import java.sql.ResultSet;
import java.sql.Statement;
import java.time.Instant;
import java.util.ArrayList;
import java.util.List;
import javax.sql.DataSource;

/**
 * Java's db-scheduler itself (the version Ekbatan uses) with its table named {@code schema.table}:
 * the client schedules into {@code orders_jobs.scheduled_tasks} and reads it back, and a name that
 * is not a table name is tried too. Args: {@code pg|mysql} and the JDBC URL (user and password in
 * it). Prints UPSTREAM lines; run.sh compares them with Rust's.
 */
public class UpstreamSchemaTable {
    public static void main(String[] args) throws Exception {
        String db = args[0];
        DataSource ds;
        if (db.equals("pg")) {
            var pg = new org.postgresql.ds.PGSimpleDataSource();
            pg.setUrl(args[1]);
            ds = pg;
        } else {
            var my = new com.mysql.cj.jdbc.MysqlDataSource();
            my.setUrl(args[1]);
            ds = my;
        }
        String create = db.equals("pg") ? "CREATE SCHEMA orders_jobs" : "CREATE DATABASE orders_jobs";
        String table = db.equals("pg")
                ? "CREATE TABLE orders_jobs.scheduled_tasks (task_name TEXT NOT NULL, task_instance TEXT NOT NULL,"
                        + " task_data BYTEA, execution_time TIMESTAMP WITH TIME ZONE NOT NULL, picked BOOLEAN NOT NULL,"
                        + " picked_by TEXT, last_success TIMESTAMP WITH TIME ZONE, last_failure TIMESTAMP WITH TIME ZONE,"
                        + " consecutive_failures INT, last_heartbeat TIMESTAMP WITH TIME ZONE, version BIGINT NOT NULL,"
                        + " priority SMALLINT, PRIMARY KEY (task_name, task_instance))"
                : "CREATE TABLE orders_jobs.scheduled_tasks (task_name VARCHAR(100) NOT NULL,"
                        + " task_instance VARCHAR(100) NOT NULL, task_data BLOB, execution_time DATETIME(6) NOT NULL,"
                        + " picked BOOLEAN NOT NULL, picked_by VARCHAR(50), last_success DATETIME(6) NULL,"
                        + " last_failure DATETIME(6) NULL, consecutive_failures INT, last_heartbeat DATETIME(6) NULL,"
                        + " version BIGINT NOT NULL, priority SMALLINT, PRIMARY KEY (task_name, task_instance))";
        try (Connection c = ds.getConnection(); Statement s = c.createStatement()) {
            s.execute(create);
            s.execute(table);
        }
        OneTimeTask<Void> task = Tasks.oneTime("billing-report").execute((inst, ctx) -> {});
        SchedulerClient client = SchedulerClient.Builder.create(ds, task)
                .tableName("orders_jobs.scheduled_tasks")
                .build();
        client.scheduleIfNotExists(task.instance("1"), Instant.now());
        System.out.println("UPSTREAM " + db + ".schema_table.scheduled: " + client.getScheduledExecutions().size());
        System.out.println("UPSTREAM " + db + ".schema_table.rows: " + rows(ds, "orders_jobs.scheduled_tasks"));
        String bad = "scheduled tasks; drop table x";
        String built;
        String scheduled;
        try {
            SchedulerClient badClient = SchedulerClient.Builder.create(ds, task).tableName(bad).build();
            built = "ok";
            try {
                badClient.scheduleIfNotExists(task.instance("2"), Instant.now());
                scheduled = "ok";
            } catch (RuntimeException e) {
                scheduled = "fails";
            }
        } catch (RuntimeException e) {
            built = "fails";
            scheduled = "-";
        }
        System.out.println("UPSTREAM " + db + ".bad_name.build: " + built);
        System.out.println("UPSTREAM " + db + ".bad_name.schedule: " + scheduled);
    }

    private static String rows(DataSource ds, String table) throws Exception {
        List<String> out = new ArrayList<>();
        try (Connection c = ds.getConnection();
                Statement s = c.createStatement();
                ResultSet r = s.executeQuery("SELECT task_name, task_instance FROM " + table
                        + " ORDER BY task_name, task_instance")) {
            while (r.next()) {
                out.add(r.getString(1) + "/" + r.getString(2));
            }
        }
        return out.isEmpty() ? "-" : String.join(",", out);
    }
}
