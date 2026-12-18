//! Several hosts in one MySQL or MariaDB URL (`mysql://h1:p1,h2:p2/db`, `mariadb://...`), on two
//! real servers of each: MySQL 8.4 and MariaDB 11.8. mysql_async reads one host from a URL;
//! Ekbatan reads the list itself and tries each host in turn, going where Java's drivers go when
//! they fail over (measured: docs/MYSQL-HOSTS-LEDGER.md).
//!
//! - The app's pool, the migrator and the distributed jobs connect to the second host past a
//!   first that refuses the connection, one no DNS finds, and one that takes the connection and
//!   never answers (`connect_timeout` bounds each try) - from a YAML and a TOML file and in code.
//! - A server with no connection to spare sends the walk on, whether it says so during the login
//!   or in place of its greeting (every slot taken: the error comes without its state).
//! - A server that turns the login down (a wrong password, no such database) ends the walk there:
//!   the host after it is not tried, and the message says so.
//! - A pool that writes passes over a server that only reads (`read_only`); a shard's
//!   `secondary_config` takes it; `target_session_attrs` says otherwise either way.
//! - A host name's addresses are each tried, each with its own `connect_timeout`.
//! - When every host fails, the message gives each one's reason, a host named by its place as
//!   written. The password shows nowhere: in no error, `Debug` or log line.
//!
//! Each host's own name in the certificate check: `tls.rs`. The rules on their own, with fake
//! servers: `ekbatan`'s unit tests.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use common::{
    Cluster, FirstAddress, GLOBAL, MEXICO, PASSWORD, app_sees, capture_logs, localhost_addresses,
    migrator_saw, name_with_two_addresses, no_password_logged, port_of, read_from_files,
    silent_server, start,
};
use ekbatan::aio::{AsyncDatabaseRegistry, AsyncDistributedJob};
use ekbatan::distributed_jobs::{ExecutionContext, FixedDelay, IntoSchedule, JobRegistry};
use ekbatan::migration::Migrator;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect, EkbatanConfig, Error};

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    several_hosts(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    several_hosts(Dialect::MariaDb).await;
}

/// Each case in turn, on two servers: A (the first shard's) and B (the second's).
async fn several_hosts(dialect: Dialect) {
    capture_logs();
    let cluster = start(dialect).await;
    let servers = Servers::of(&cluster).await;
    each_host_is_tried_in_turn_until_one_connects(&servers).await;
    the_jobs_run_on_a_url_whose_first_host_is_dead(&cluster, &servers).await;
    a_login_turned_down_ends_the_walk(&servers).await;
    a_server_with_no_connection_to_spare_sends_the_walk_on(&servers).await;
    a_pool_that_writes_passes_over_a_server_that_only_reads(&servers).await;
    each_address_of_a_name_gets_its_own_try(&servers).await;
    the_sessions_set_up_is_part_of_each_try(&servers).await;
    no_password_logged();
}

/// The two servers of a test: each one's `host:port` and the name it reports (`@@hostname`).
struct Servers<'a> {
    cluster: &'a Cluster,
    dialect: Dialect,
    a: String,
    b: String,
    a_name: String,
    b_name: String,
}

impl<'a> Servers<'a> {
    async fn of(cluster: &'a Cluster) -> Servers<'a> {
        let address = |shard| {
            let server = &cluster.shard(shard).server;
            format!("127.0.0.1:{}", port_of(&server.config("test").url))
        };
        let name = async |shard| {
            let server = &cluster.shard(shard).server;
            server.texts("test", "SELECT @@hostname").await.remove(0)
        };
        let (a_name, b_name) = (name(GLOBAL).await, name(MEXICO).await);
        assert_ne!(a_name, b_name);
        Servers {
            cluster,
            dialect: cluster.dialect,
            a: address(GLOBAL),
            b: address(MEXICO),
            a_name,
            b_name,
        }
    }

    /// `sql`, run as root on server A or B, in `database`.
    async fn run(&self, on_a: bool, database: &str, sql: &str) {
        let shard = if on_a { GLOBAL } else { MEXICO };
        self.cluster
            .shard(shard)
            .server
            .run_sql(database, sql)
            .await;
    }

    /// `sql` on both servers.
    async fn run_on_both(&self, database: &str, sql: &str) {
        self.run(true, database, sql).await;
        self.run(false, database, sql).await;
    }

    /// Which of the two the name a session reports is.
    fn which(&self, name: &str) -> &'static str {
        match name {
            _ if name == self.a_name => "A",
            _ if name == self.b_name => "B",
            _ => panic!("neither server: {name}"),
        }
    }

    /// A config for `database` on a URL naming `hosts`, written as an app writes its own
    /// database's (MariaDB's `mariadb://`), logging in as `login`, with `properties`.
    fn config(
        &self,
        hosts: &[&str],
        database: &str,
        login: (&str, Option<&str>),
        properties: &[(&str, &str)],
    ) -> DataSourceConfig {
        let scheme = match self.dialect {
            Dialect::MariaDb => "mariadb",
            _ => "mysql",
        };
        DataSourceConfig {
            username: Some(login.0.to_owned()),
            password: login.1.map(str::to_owned),
            data_source_properties: properties
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            ..DataSourceConfig::new(
                self.dialect,
                format!("{scheme}://{}/{database}", hosts.join(",")),
                5,
            )
        }
    }
}

/// The root login of the test servers.
const ROOT: (&str, Option<&str>) = ("root", None);

/// A first host that is dead, a second that is server A: the app's pool and the migrator connect
/// to A, from a YAML and a TOML file and in code, whichever way the first is dead.
async fn each_host_is_tried_in_turn_until_one_connects(servers: &Servers<'_>) {
    let dialect = servers.dialect;
    let (silent, holder) = silent_server().await;
    let silent = format!("127.0.0.1:{silent}");
    let mut n = 0;
    for (dead, case) in [
        ("127.0.0.1:1", "a first host that refuses the connection"),
        ("no-such-host.invalid:3306", "a first host no DNS finds"),
        (
            silent.as_str(),
            "a first host that takes the connection and never answers, connect_timeout 1",
        ),
    ] {
        for form in ["YAML", "TOML", "in code"] {
            n += 1;
            let database = format!("hosts_{n}");
            servers
                .run(true, "test", &format!("CREATE DATABASE {database}"))
                .await;
            let properties = [("connect_timeout", "1")];
            let in_code = servers.config(&[dead, &servers.a], &database, ROOT, &properties);
            let config = match form {
                "in code" => in_code,
                _ => read_from_files(
                    &format!("mysql-hosts-{database}"),
                    &in_code,
                    &[("connect_timeout", "\"1\"")],
                )
                .into_iter()
                .find(|(read, _)| *read == form)
                .map(|(_, config)| config.unwrap_or_else(|e| panic!("{form}: {e}")))
                .unwrap(),
            };
            let started = Instant::now();
            let app = app_sees(&config, "DATABASE()").await.unwrap();
            let took = started.elapsed();
            let migrator = migrator_saw(&config, "DATABASE()", &format!("{dialect:?}-{database}"))
                .await
                .unwrap();
            assert_eq!(
                (app.as_str(), migrator.as_str()),
                (&*database, &*database),
                "{case}, {form}"
            );
            if dead == silent {
                // The first host was given up on after its own second, then the second tried.
                assert!(
                    took >= Duration::from_millis(900) && took < Duration::from_secs(5),
                    "{form}: {took:?}"
                );
            }
        }
        println!(
            "{dialect:?}, {case}: the app and the migrator connected to the second host, from a \
             YAML and a TOML file and in code"
        );
    }
    holder.abort();
}

/// db-scheduler's connections come from the app's pool: its jobs run on a URL whose first host
/// is dead, as do the migrations that make its table.
async fn the_jobs_run_on_a_url_whose_first_host_is_dead(cluster: &Cluster, servers: &Servers<'_>) {
    let config = servers.config(&["127.0.0.1:1", &servers.a], "test", ROOT, &[]);
    Migrator::migrate(&config, [cluster.migrations()])
        .await
        .unwrap();
    let runs = Arc::new(AtomicU32::new(0));
    let jobs = JobRegistry::builder()
        .connection_provider(ConnectionProvider::from_config(&config).unwrap())
        .poll_interval(Duration::from_millis(50))
        .heartbeat_interval(Duration::from_secs(1))
        .shutdown_max_wait(Duration::from_secs(2))
        .with_job(Counting {
            schedule: FixedDelay::of_millis(200).unwrap(),
            runs: runs.clone(),
        })
        .build()
        .await
        .unwrap();
    jobs.start().await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    jobs.stop().await;
    let runs = runs.load(Ordering::SeqCst);
    assert!(runs >= 3, "{runs} runs");
    println!(
        "{:?}, a URL whose first host is dead: the migrations made scheduled_tasks, and a 200 ms \
         job ran {runs} times in 2 s on db-scheduler",
        servers.dialect
    );
}

/// A job that counts its runs.
struct Counting {
    schedule: FixedDelay,
    runs: Arc<AtomicU32>,
}

impl AsyncDistributedJob for Counting {
    fn name(&self) -> String {
        "counting-on-two-mysql-hosts".to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(self.schedule)
    }

    async fn execute(&self, _: &ExecutionContext) -> Result<(), Error> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// A server that turns the login down ends the walk there, as Java's drivers end it when they
/// fail over: a password that is wrong on A (right on B), a database A lacks (B has it). B is
/// never tried, the message says so; the password shows nowhere.
async fn a_login_turned_down_ends_the_walk(servers: &Servers<'_>) {
    let dialect = servers.dialect;
    servers
        .run(false, "test", "CREATE DATABASE only_on_b")
        .await;
    servers
        .run(
            true,
            "test",
            "CREATE USER 'app7'@'%' IDENTIFIED BY 'not-the-one-7'",
        )
        .await;
    servers
        .run(
            false,
            "test",
            &format!("CREATE USER 'app7'@'%' IDENTIFIED BY '{PASSWORD}'"),
        )
        .await;
    servers
        .run_on_both("test", "GRANT ALL ON test.* TO 'app7'@'%'")
        .await;
    let app7 = ("app7", Some(PASSWORD));
    for (hosts, database, login, expected) in [
        (
            vec![servers.a.as_str(), &servers.b],
            "test",
            app7,
            "connecting stopped at host 1: its server was reached but the connection failed, \
             so the host after it was not tried: host 1 - Server error: `ERROR 1045 (28000): Access denied \
             for user 'app7'",
        ),
        (
            vec![servers.a.as_str(), &servers.b],
            "only_on_b",
            ROOT,
            "connecting stopped at host 1: its server was reached but the connection failed, \
             so the host after it was not tried: host 1 - Server error: `ERROR 1049 (42000): Unknown \
             database 'only_on_b'",
        ),
        (
            vec!["127.0.0.1:1", servers.a.as_str(), &servers.b],
            "test",
            app7,
            "connecting stopped at host 2: its server was reached but the connection failed, \
             so the host after it was not tried: host 1 - Input/output error: Input/output error: Connection \
             refused",
        ),
    ] {
        let config = servers.config(&hosts, database, login, &[]);
        // The login is right on B: one host of B alone connects.
        let b_alone = servers.config(&[&servers.b], database, login, &[]);
        assert_eq!(
            servers.which(&app_sees(&b_alone, "@@hostname").await.unwrap()),
            "B"
        );
        let app = app_sees(&config, "@@hostname").await.unwrap_err();
        let migrator = Migrator::migrate(&config, [servers.cluster.migrations()])
            .await
            .unwrap_err();
        for shown in [
            app.to_string(),
            format!("{app:?}"),
            migrator.to_string(),
            format!("{migrator:?}"),
            format!("{config:?}"),
        ] {
            assert!(!shown.contains(PASSWORD), "the password is shown: {shown}");
        }
        for failed in [app.to_string(), migrator.to_string()] {
            assert!(failed.contains(expected), "{failed}");
            if hosts.len() == 3 {
                assert!(
                    failed.contains(
                        "; host 2 - Server error: `ERROR 1045 (28000): Access denied for user \
                         'app7'"
                    ),
                    "{failed}"
                );
            }
        }
        println!(
            "{dialect:?}, {} hosts: the walk ended where the login was turned down ({app})",
            hosts.len()
        );
    }
}

/// A server with no connection to spare sends the walk on to the next host, as Java's drivers
/// go on: when it says so during the login ("Too many connections", 08004), and when every slot
/// is taken, the one kept for an admin too, so it says so in place of its greeting, without a
/// state. MySQL's smallest `max_connections` here is 1, MariaDB's 10.
async fn a_server_with_no_connection_to_spare_sends_the_walk_on(servers: &Servers<'_>) {
    use mysql_async::prelude::Queryable;
    let dialect = servers.dialect;
    let spare = ("spare", Some(PASSWORD));
    for database in ["spare_1", "spare_2"] {
        servers
            .run_on_both("test", &format!("CREATE DATABASE {database}"))
            .await;
    }
    servers
        .run_on_both(
            "test",
            &format!("CREATE USER 'spare'@'%' IDENTIFIED BY '{PASSWORD}'"),
        )
        .await;
    // Rights on its databases alone: an admin would get the slot kept for one.
    for database in ["test", "spare_1", "spare_2"] {
        servers
            .run_on_both("test", &format!("GRANT ALL ON {database}.* TO 'spare'@'%'"))
            .await;
    }
    let spare_url = format!("mysql://spare:{PASSWORD}@{}/test", servers.a);
    let root_url = format!("mysql://root@{}/test", servers.a);
    let slots = if dialect == Dialect::MariaDb { 10 } else { 1 };
    let mut admin = mysql_async::Conn::from_url(&root_url).await.unwrap();
    admin
        .query_drop(format!("SET GLOBAL max_connections = {slots}"))
        .await
        .unwrap();
    admin.disconnect().await.unwrap();
    // Every slot for users taken; a session closed a moment ago can still hold one.
    let mut held = Vec::new();
    for url in std::iter::repeat_n(&spare_url, slots).chain([&root_url]) {
        let started = Instant::now();
        loop {
            match mysql_async::Conn::from_url(url).await {
                Ok(connection) => break held.push(connection),
                Err(e) if started.elapsed() < Duration::from_secs(10) => {
                    assert!(e.to_string().contains("1040"), "{e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Err(e) => panic!("{e}"),
            }
        }
        if held.len() < slots {
            continue;
        }
        let hosts = [servers.a.as_str(), &servers.b];
        let (database, refused) = if held.len() == slots {
            // A's slots for users taken: refused during the login.
            let refused = mysql_async::Conn::from_url(&spare_url).await.err().unwrap();
            assert!(
                refused.to_string().contains("ERROR 1040 (08004)"),
                "{refused}"
            );
            ("spare_1", refused)
        } else {
            // The one kept for an admin taken too: refused in place of the greeting.
            let refused = mysql_async::Conn::from_url(&root_url).await.err().unwrap();
            assert_eq!(
                refused.to_string(),
                "Server error: `ERROR 1040 (HY000): Too many connections'"
            );
            ("spare_2", refused)
        };
        let config = servers.config(&hosts, database, spare, &[]);
        let app = app_sees(&config, "@@hostname").await.unwrap();
        let migrator = migrator_saw(&config, "@@hostname", &format!("{dialect:?}-{database}"))
            .await
            .unwrap();
        assert_eq!((servers.which(&app), servers.which(&migrator)), ("B", "B"));
        println!(
            "{dialect:?}, A with no connection to spare ({refused}): the app and the migrator \
             went on to B"
        );
    }
    for connection in held {
        connection.disconnect().await.unwrap();
    }
    let started = Instant::now();
    let mut admin = loop {
        match mysql_async::Conn::from_url(&root_url).await {
            Ok(connection) => break connection,
            Err(_) if started.elapsed() < Duration::from_secs(10) => {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err(e) => panic!("{e}"),
        }
    };
    admin
        .query_drop("SET GLOBAL max_connections = 151")
        .await
        .unwrap();
    admin.disconnect().await.unwrap();
}

/// A pool that writes - the app's, the migrator's - passes over a server that only reads when
/// its URL names several hosts; a shard's `secondary_config`, a replica, takes it.
/// `target_session_attrs` says otherwise either way; one host alone is taken unchecked.
async fn a_pool_that_writes_passes_over_a_server_that_only_reads(servers: &Servers<'_>) {
    let dialect = servers.dialect;
    servers
        .run_on_both("test", "CREATE DATABASE only_reads")
        .await;
    servers.run(true, "test", "SET GLOBAL read_only = ON").await;
    // A number on both: MariaDB says OFF or ON as text.
    let read_only = "CAST(@@global.read_only + 0 AS CHAR)";
    let both = [servers.a.as_str(), &servers.b];
    let config = |hosts: &[&str], properties: &[(&str, &str)]| {
        servers.config(hosts, "only_reads", ROOT, properties)
    };
    assert_eq!(app_sees(&config(&both, &[]), read_only).await.unwrap(), "0");
    assert_eq!(
        migrator_saw(
            &config(&both, &[]),
            read_only,
            &format!("{dialect:?}-only-reads")
        )
        .await
        .unwrap(),
        "0"
    );
    let any = [("target_session_attrs", "any")];
    assert_eq!(
        app_sees(&config(&both, &any), read_only).await.unwrap(),
        "1"
    );
    assert_eq!(
        app_sees(&config(&[&servers.a], &[]), read_only)
            .await
            .unwrap(),
        "1"
    );
    let read_write = [("target_session_attrs", "read-write")];
    let refused = app_sees(&config(&[&servers.a], &read_write), read_only)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains(
            "the server only reads (read_only or innodb_read_only is ON); a pool that only reads \
             takes it with target_session_attrs=any"
        ),
        "{refused}"
    );

    // A shard whose primary and secondary both name A then B.
    let url = config(&both, &[]).url;
    let yaml = format!(
        "ekbatan:\n  namespace: example.wallet\n  sharding:\n    default-shard:\n      group: 0\n      \
         member: 0\n    groups:\n      - group: 0\n        name: global\n        members:\n          \
         - member: 0\n            name: global\n            configs:\n              \
         primary-config:\n                url: \"{url}\"\n                username: root\n              \
         secondary-config:\n                url: \"{url}\"\n                username: root\n"
    );
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("mysql-hosts-replica-{dialect:?}.yaml"));
    std::fs::write(&path, yaml).unwrap();
    let sharding = EkbatanConfig::load(&path).unwrap().sharding.unwrap();
    let registry = AsyncDatabaseRegistry::from_sharding_config(&sharding).unwrap();
    let seen = async |db: Result<ekbatan::aio::AsyncDb<'_>, Error>| {
        db.unwrap()
            .get_result::<String, _>(diesel::select(diesel::dsl::sql::<diesel::sql_types::Text>(
                read_only,
            )))
            .await
            .unwrap()
    };
    assert_eq!(seen(registry.primary(GLOBAL)).await, "0");
    assert_eq!(seen(registry.secondary(GLOBAL)).await, "1");
    servers
        .run(true, "test", "SET GLOBAL read_only = OFF")
        .await;
    println!(
        "{dialect:?}, A only reading, then B: the app and the migrator passed over A, as did \
         read-write with A alone ({refused}); any took A, and A alone was taken; a shard's \
         primary went to B, its secondary to A"
    );
}

/// `localhost`'s addresses are each tried, each with its own `connect_timeout`: past a first
/// address that takes the connection and never answers, and one that gives no reply at all, the
/// second address is tried. A first address whose server turns the login down ends the walk:
/// the name's second address is not tried.
async fn each_address_of_a_name_gets_its_own_try(servers: &Servers<'_>) {
    let dialect = servers.dialect;
    let addresses = localhost_addresses().await;
    let a: std::net::SocketAddr = servers.a.parse().unwrap();
    let b: std::net::SocketAddr = servers.b.parse().unwrap();
    for first in [FirstAddress::Silent, FirstAddress::NoReply] {
        let (port, stop) = name_with_two_addresses(&addresses, first, b).await;
        let config = servers.config(
            &[&format!("localhost:{port}")],
            "test",
            ROOT,
            &[("connect_timeout", "1")],
        );
        let started = Instant::now();
        let app = app_sees(&config, "@@hostname").await.unwrap();
        let took = started.elapsed();
        for server in stop {
            server.abort();
        }
        assert_eq!(servers.which(&app), "B", "{first:?}");
        assert!(
            took >= Duration::from_millis(900) && took < Duration::from_secs(5),
            "{first:?}: {took:?}"
        );
        println!(
            "{dialect:?}, localhost's first address {first:?}: the app went on to its second \
             after {took:.1?}"
        );
    }
    // app7's password is wrong on A, right on B.
    let (port, stop) = name_with_two_addresses(&addresses, FirstAddress::LeadsTo(a), b).await;
    let config = servers.config(
        &[&format!("localhost:{port}")],
        "test",
        ("app7", Some(PASSWORD)),
        &[("connect_timeout", "1")],
    );
    let refused = app_sees(&config, "@@hostname")
        .await
        .unwrap_err()
        .to_string();
    for server in stop {
        server.abort();
    }
    assert!(
        refused.contains("Server error: `ERROR 1045 (28000): Access denied for user 'app7'")
            && !refused.contains("address 2"),
        "{refused}"
    );
    println!(
        "{dialect:?}, localhost's first address on a server turning the login down: the walk \
         ended there ({refused})"
    );
}

/// The session's set-up - Ekbatan's `SET`s and `init_command` - is part of each try, as on
/// PostgreSQL: a set-up that fails ends the walk there, the host after it not tried; one that
/// takes longer than `connect_timeout` is cut by it.
async fn the_sessions_set_up_is_part_of_each_try(servers: &Servers<'_>) {
    let dialect = servers.dialect;
    let hosts = [servers.a.as_str(), &servers.b];
    let failing = servers.config(
        &hosts,
        "test",
        ROOT,
        &[("init_command", "SELECT * FROM no_such_table")],
    );
    let app = app_sees(&failing, "@@hostname")
        .await
        .unwrap_err()
        .to_string();
    let migrator = Migrator::migrate(&failing, [servers.cluster.migrations()])
        .await
        .unwrap_err()
        .to_string();
    for failed in [&app, &migrator] {
        assert!(
            failed.contains(
                "connecting stopped at host 1: its server was reached but the connection failed, \
                 so the host after it was not tried: host 1 - "
            ) && failed.contains("no_such_table"),
            "{failed}"
        );
    }
    let slow = servers.config(
        &[&servers.a],
        "test",
        ROOT,
        &[("init_command", "DO SLEEP(3)"), ("connect_timeout", "1")],
    );
    let started = Instant::now();
    let app = app_sees(&slow, "@@hostname").await.unwrap_err().to_string();
    let took = started.elapsed();
    assert!(
        app.contains("connecting timed out after 1s (connect_timeout)"),
        "{app}"
    );
    assert!(took < Duration::from_millis(2500), "{took:?}");
    println!(
        "{dialect:?}: an init_command that fails ended the walk at host 1 ({migrator}); one that \
         sleeps 3 s was cut by connect_timeout after {took:.1?}"
    );
}

/// Every host dead: the app and the migrator fail, giving each host's reason, a host named by
/// its place as written (its name can be a setting's value, never printed), never the password.
/// One host keeps the driver's own message.
#[tokio::test(flavor = "multi_thread")]
async fn when_every_host_fails_each_ones_reason_is_given() {
    capture_logs();
    let (silent, holder) = silent_server().await;
    let silent = format!("127.0.0.1:{silent}");
    for (dialect, scheme) in [(Dialect::MySql, "mysql"), (Dialect::MariaDb, "mariadb")] {
        let config = DataSourceConfig {
            username: Some("wallet_app".to_owned()),
            password: Some(PASSWORD.to_owned()),
            data_source_properties: vec![("connect_timeout".to_owned(), "1".to_owned())],
            ..DataSourceConfig::new(
                dialect,
                format!("{scheme}://127.0.0.1:1,no-such-host.invalid:3306,{silent}/app"),
                5,
            )
        };
        let migrations = format!("{}/migrations/mysql", env!("CARGO_MANIFEST_DIR"));
        let app = app_sees(&config, "'x'").await.unwrap_err();
        let migrator = Migrator::migrate(&config, [&migrations]).await.unwrap_err();
        for shown in [
            app.to_string(),
            format!("{app:?}"),
            migrator.to_string(),
            format!("{migrator:?}"),
            format!("{config:?}"),
        ] {
            assert!(
                !shown.contains(PASSWORD),
                "{dialect:?}: the password is shown"
            );
        }
        for failed in [app.to_string(), migrator.to_string()] {
            for expected in [
                "connecting failed on each of the 3 hosts, tried in turn: ",
                "host 1 - Input/output error: Input/output error: Connection refused",
                "; host 2 - Input/output error: Input/output error: failed to lookup address \
                 information",
                "; host 3 - connecting timed out after 1s (connect_timeout)",
            ] {
                assert!(failed.contains(expected), "{dialect:?}: {failed}");
            }
            // A host is named by its place: its name can be a setting's value.
            assert!(!failed.contains("no-such-host"), "{dialect:?}: {failed}");
        }
        println!("{dialect:?}, every host dead: the app and the migrator refused ({app})");
        let one = DataSourceConfig {
            url: format!("{scheme}://127.0.0.1:1/app"),
            ..config.clone()
        };
        let app = app_sees(&one, "'x'").await.unwrap_err().to_string();
        assert!(
            app.contains("Input/output error: Input/output error: Connection refused")
                && !app.contains("each of"),
            "{app}"
        );
        println!("{dialect:?}, one host, dead: the driver's own message ({app})");
    }
    holder.abort();
    no_password_logged();
}
