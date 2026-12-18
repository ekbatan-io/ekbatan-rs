//! The forms of URL Ekbatan for Rust reads, on a real PostgreSQL 17 (the user's decisions of
//! 2026-12-13: Ekbatan refuses only what Java refuses).
//!
//! - Several hosts in one URL, as Java's driver reads them: `postgres://h1:p1,h2:p2/db` from a
//!   YAML and a TOML file and in code, and a `key=value` string in code.
//!   Each host is tried in turn until one connects - by the app's pool, by the migrator, by the
//!   distributed jobs (db-scheduler) - past a first host that refuses the connection, one no DNS
//!   finds, and one that takes the connection and never answers (`connect_timeout`, a property
//!   or written in the URL, bounds each try). A host name's addresses are each tried, each with
//!   its own `connect_timeout`. When every host fails, the message gives each one's reason. The
//!   driver's choices among them stay: `target_session_attrs=read-write` passes over a server
//!   that only reads, `load_balance_hosts=random` tries them in a random order. The walk goes
//!   where libpq's goes: a server reached where the connection then fails ends it, one
//!   starting up or only reading sends it to the next host.
//! - No login inside the URL: a `key=value` string's `user` and `password`, which tokio-postgres
//!   read and logged in with, are refused before connecting, as a URL's are; an `@` after the
//!   host part belongs to its value and ends no login. The password shows nowhere: in no error,
//!   `Debug`, log line or line of this test's output.
//!
//! Several hosts on MySQL and MariaDB: `mysql_hosts.rs`. Each host's own name in the certificate
//! check: `tls.rs`; its own `.pgpass` line: `pg_environment.rs`.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use common::{
    FirstAddress, GLOBAL, PASSWORD, address_of, app_sees, capture_logs, localhost_addresses,
    migrator_saw, name_with_two_addresses, no_password_logged, port_of, read_from_files,
    silent_server, start,
};
use ekbatan::aio::AsyncDistributedJob;
use ekbatan::distributed_jobs::{ExecutionContext, FixedDelay, IntoSchedule, JobRegistry};
use ekbatan::migration::Migrator;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect, Error};

/// `base`'s login and `properties`, on a URL naming `hosts` (each `host:port`) and `database`,
/// written in `form`: `postgres://` in a YAML or a TOML file, `postgres://` or a `key=value`
/// string in code.
fn config_in(
    form: &str,
    base: &DataSourceConfig,
    hosts: &[&str],
    database: &str,
    properties: &[(&str, &str)],
) -> DataSourceConfig {
    let url = format!("postgres://{}/{database}", hosts.join(","));
    match form {
        "YAML" | "TOML" => {
            let written: Vec<(&str, String)> = properties
                .iter()
                .map(|(name, value)| (*name, format!("\"{value}\"")))
                .collect();
            let written: Vec<(&str, &str)> = written
                .iter()
                .map(|(name, value)| (*name, value.as_str()))
                .collect();
            read_from_files(
                &format!("connection-urls-{database}"),
                &DataSourceConfig {
                    url,
                    ..base.clone()
                },
                &written,
            )
            .into_iter()
            .find(|(read, _)| *read == form)
            .map(|(_, config)| config.unwrap_or_else(|e| panic!("{form}: {e}")))
            .unwrap()
        }
        _ => {
            let url = if form == "key=value" {
                let (names, ports): (Vec<&str>, Vec<&str>) = hosts
                    .iter()
                    .map(|host| host.rsplit_once(':').unwrap())
                    .unzip();
                format!(
                    "host={} port={} dbname={database}",
                    names.join(","),
                    ports.join(",")
                )
            } else {
                url
            };
            DataSourceConfig {
                url,
                data_source_properties: properties
                    .iter()
                    .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                    .collect(),
                ..base.clone()
            }
        }
    }
}

/// A first host that is dead, a second that is the server: the app's pool and the migrator
/// connect to the second, in every form of URL, whichever way the first is dead.
#[tokio::test(flavor = "multi_thread")]
async fn each_host_is_tried_in_turn_until_one_connects() {
    capture_logs();
    let cluster = start(Dialect::Postgres).await;
    let base = cluster.config(GLOBAL);
    let live = format!("127.0.0.1:{}", port_of(&base.url));
    let (silent, holder) = silent_server().await;
    let silent = format!("127.0.0.1:{silent}");
    let mut n = 0;
    for (dead, case, properties) in [
        (
            "127.0.0.1:1",
            "a first host that refuses the connection",
            &[][..],
        ),
        (
            "no-such-host.invalid:5432",
            "a first host no DNS finds",
            &[],
        ),
        (
            silent.as_str(),
            "a first host that takes the connection and never answers, connect_timeout 1",
            &[("connect_timeout", "1")],
        ),
    ] {
        for form in ["YAML", "TOML", "postgres://", "key=value"] {
            n += 1;
            let database = format!("hosts_{n}");
            cluster
                .run_sql(GLOBAL, &format!("CREATE DATABASE {database}"))
                .await;
            let config = config_in(form, &base, &[dead, &live], &database, properties);
            let started = Instant::now();
            let app = app_sees(&config, "current_database()").await.unwrap();
            let app_took = started.elapsed();
            let migrator = migrator_saw(&config, "current_database()", &database)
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
                    app_took >= Duration::from_millis(900) && app_took < Duration::from_secs(5),
                    "{form}: {app_took:?}"
                );
            }
        }
        println!(
            "{case}: the app and the migrator connected to the second host, from a YAML and a \
             TOML file (postgres://), a postgres:// URL and a key=value string"
        );
    }
    // Without connect_timeout nothing gives up on a host that never answers, as with libpq: the
    // second host is never tried, and the caller's wait ends at the pool's pool_timeout.
    let stuck = DataSourceConfig {
        pool_timeout: Some(Duration::from_secs(2)),
        ..config_in("postgres://", &base, &[&silent, &live], "postgres", &[])
    };
    let started = Instant::now();
    let waited = app_sees(&stuck, "current_database()").await.unwrap_err();
    let took = started.elapsed();
    assert!(
        took >= Duration::from_secs(2) && took < Duration::from_secs(10),
        "{took:?}: {waited}"
    );
    assert!(
        waited
            .to_string()
            .contains("timed out waiting for a connection from the pool after 2s (pool_timeout)"),
        "{waited}"
    );
    println!(
        "a first host that never answers, without connect_timeout: the second never tried, the \
         caller's wait ended by pool_timeout after {took:.1?} ({waited})"
    );
    holder.abort();
}

/// Two servers, the first only reading (`default_transaction_read_only`): the driver's own
/// choices among the hosts, as libpq makes them. Without a setting the first host is taken; with
/// `target_session_attrs=read-write` the app and the migrator pass over the one that only reads;
/// `load_balance_hosts=random` reaches both, in a random order.
#[tokio::test(flavor = "multi_thread")]
async fn the_driver_chooses_among_the_hosts_as_libpq_does() {
    capture_logs();
    let (reading, writing) = tokio::join!(start(Dialect::Postgres), start(Dialect::Postgres));
    reading
        .run_sql(
            GLOBAL,
            "ALTER SYSTEM SET default_transaction_read_only = on",
        )
        .await;
    reading.run_sql(GLOBAL, "SELECT pg_reload_conf()").await;
    let base = writing.config(GLOBAL);
    let database = base.url.rsplit('/').next().unwrap().to_owned();
    let url = format!(
        "postgres://127.0.0.1:{},127.0.0.1:{}/{database}",
        port_of(&reading.config(GLOBAL).url),
        port_of(&base.url)
    );
    let config = |properties: &[(&str, &str)]| DataSourceConfig {
        url: url.clone(),
        data_source_properties: properties
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect(),
        ..base.clone()
    };
    let read_only = "current_setting('transaction_read_only')";
    assert_eq!(app_sees(&config(&[]), read_only).await.unwrap(), "on");
    let read_write = config(&[("target_session_attrs", "read-write")]);
    assert_eq!(app_sees(&read_write, read_only).await.unwrap(), "off");
    assert_eq!(
        migrator_saw(&read_write, read_only, "read-write")
            .await
            .unwrap(),
        "off"
    );
    println!(
        "the first of two servers only reading: taken by default; passed over by the app and the \
         migrator with target_session_attrs=read-write"
    );
    let random = config(&[("load_balance_hosts", "random")]);
    let mut seen = std::collections::BTreeMap::new();
    for _ in 0..20 {
        *seen
            .entry(app_sees(&random, read_only).await.unwrap())
            .or_insert(0) += 1;
    }
    assert_eq!(seen.len(), 2, "{seen:?}");
    println!(
        "load_balance_hosts=random, 20 new pools: the reading server {} times, the writing one {}",
        seen["on"], seen["off"]
    );
}

/// Every host dead: the app and the migrator fail, giving each host's reason, the host named by
/// its place as written (its name can be a setting's value, never printed), never the password.
/// One host keeps the driver's own message.
#[tokio::test(flavor = "multi_thread")]
async fn when_every_host_fails_each_ones_reason_is_given() {
    capture_logs();
    let cluster = start(Dialect::Postgres).await;
    let (silent, holder) = silent_server().await;
    let login = DataSourceConfig {
        username: Some("wallet_app".to_owned()),
        password: Some(PASSWORD.to_owned()),
        ..cluster.config(GLOBAL)
    };
    let silent = format!("127.0.0.1:{silent}");
    let hosts = ["127.0.0.1:1", "no-such-host.invalid:5432", silent.as_str()];
    for form in ["YAML", "postgres://", "key=value"] {
        let config = config_in(
            form,
            &login,
            &hosts,
            "postgres",
            &[("connect_timeout", "1")],
        );
        let app = app_sees(&config, "'x'").await.unwrap_err();
        let migrator = Migrator::migrate(&config, [cluster.migrations()])
            .await
            .unwrap_err();
        for shown in [
            app.to_string(),
            format!("{app:?}"),
            migrator.to_string(),
            format!("{migrator:?}"),
            format!("{config:?}"),
        ] {
            assert!(!shown.contains(PASSWORD), "{form}: the password is shown");
        }
        for failed in [app.to_string(), migrator.to_string()] {
            for expected in [
                "connecting failed on each of the 3 hosts, tried in turn: ",
                "host 1 - error connecting to server: Connection refused",
                "; host 2 - error connecting to server",
                "; host 3 - connecting timed out after 1s (connect_timeout)",
            ] {
                assert!(failed.contains(expected), "{form}: {failed}");
            }
            // A host is named by its place: its name can be a setting's value.
            assert!(!failed.contains("no-such-host"), "{form}: {failed}");
        }
        println!("{form}, every host dead: the app and the migrator refused ({app})");
    }
    let one = DataSourceConfig {
        url: "postgres://127.0.0.1:1/postgres".to_owned(),
        ..login.clone()
    };
    let app = app_sees(&one, "'x'").await.unwrap_err().to_string();
    assert!(
        app.contains("error connecting to server: Connection refused") && !app.contains("each of"),
        "{app}"
    );
    println!("one host, dead: the driver's own message ({app})");
    holder.abort();
    no_password_logged();
}

/// `connect_timeout` written in the URL, where libpq reads it, bounds each try as the property
/// does: a first host that takes the connection and never answers is given up on after its own
/// second, in a `postgres://` URL and a `key=value` string, by the app and the migrator. (tokio-
/// postgres read the URL's as a limit on reaching the server alone: such a host was waited on
/// for good.)
#[tokio::test(flavor = "multi_thread")]
async fn connect_timeout_written_in_the_url_bounds_each_try() {
    capture_logs();
    let cluster = start(Dialect::Postgres).await;
    let base = cluster.config(GLOBAL);
    let live = port_of(&base.url);
    let (silent, holder) = silent_server().await;
    for form in ["postgres://", "key=value"] {
        let database = format!("in_url_{}", if form == "key=value" { 2 } else { 1 });
        cluster
            .run_sql(GLOBAL, &format!("CREATE DATABASE {database}"))
            .await;
        let url = match form {
            "postgres://" => format!(
                "postgres://127.0.0.1:{silent},127.0.0.1:{live}/{database}?connect_timeout=1"
            ),
            _ => format!(
                "host=127.0.0.1,127.0.0.1 port={silent},{live} dbname={database} \
                 connect_timeout=1"
            ),
        };
        let config = DataSourceConfig {
            url,
            ..base.clone()
        };
        let started = Instant::now();
        let app = app_sees(&config, "current_database()").await.unwrap();
        let took = started.elapsed();
        let migrator = migrator_saw(&config, "current_database()", &database)
            .await
            .unwrap();
        assert_eq!(
            (app.as_str(), migrator.as_str()),
            (&*database, &*database),
            "{form}"
        );
        assert!(
            took >= Duration::from_millis(900) && took < Duration::from_secs(5),
            "{form}: {took:?}"
        );
        println!(
            "{form}, connect_timeout=1 in the URL: past a first host that never answers after \
             {took:.1?}, for the app and the migrator"
        );
    }
    holder.abort();
    no_password_logged();
}

/// A host name's addresses are each tried, `connect_timeout` bounding each, as libpq tries them:
/// `localhost`'s first address takes the connection and never answers, or gives no reply at all,
/// and its second leads to the server. The app and the migrator reach it after the first's own
/// second, the name alone in the URL or followed by a host that is dead. (One timer for the
/// whole name ran out on the first address: the second was never tried, and the walk went on to
/// the next host.)
#[tokio::test(flavor = "multi_thread")]
async fn each_address_of_a_name_gets_its_own_try() {
    capture_logs();
    let cluster = start(Dialect::Postgres).await;
    let base = cluster.config(GLOBAL);
    let addresses = localhost_addresses().await;
    let mut n = 0;
    for first in [FirstAddress::Silent, FirstAddress::NoReply] {
        for then_dead in [false, true] {
            n += 1;
            let (port, servers) =
                name_with_two_addresses(&addresses, first, address_of(&cluster)).await;
            let database = format!("addresses_{n}");
            cluster
                .run_sql(GLOBAL, &format!("CREATE DATABASE {database}"))
                .await;
            let hosts = match then_dead {
                false => format!("localhost:{port}"),
                true => format!("localhost:{port},127.0.0.1:1"),
            };
            let config = DataSourceConfig {
                url: format!("postgres://{hosts}/{database}"),
                data_source_properties: vec![("connect_timeout".to_owned(), "1".to_owned())],
                ..base.clone()
            };
            let started = Instant::now();
            let app = app_sees(&config, "current_database()").await.unwrap();
            let took = started.elapsed();
            let migrator = migrator_saw(&config, "current_database()", &database)
                .await
                .unwrap();
            for server in servers {
                server.abort();
            }
            assert_eq!(
                (app.as_str(), migrator.as_str()),
                (&*database, &*database),
                "{first:?}, then a dead host: {then_dead}"
            );
            assert!(
                took >= Duration::from_millis(900) && took < Duration::from_secs(5),
                "{first:?}: {took:?}"
            );
            println!(
                "localhost ({addresses:?}), its first address {first:?}{}: the app and the \
                 migrator reached the server by its second address, after {took:.1?}",
                if then_dead {
                    ", a dead host after it"
                } else {
                    ""
                }
            );
        }
    }
    no_password_logged();
}

/// The walk goes where libpq's goes (measured against libpq 18):
/// - a server reached where the connection then fails ends it: here a first host without
///   the database, so the host after it - a live server - is never tried, by the app or the
///   migrator;
/// - a server starting up (57P03), or one only reading with `target_session_attrs=read-write`,
///   sends it to the next host, passing over the name's other addresses: `localhost`'s first
///   address is such a server, its second leads to server A, the next host is server B, and the
///   app and the migrator end up on B.
#[tokio::test(flavor = "multi_thread")]
async fn the_walk_goes_where_libpqs_goes() {
    capture_logs();
    let (a, b, reading) = tokio::join!(
        start(Dialect::Postgres),
        start(Dialect::Postgres),
        start(Dialect::Postgres)
    );
    let base = a.config(GLOBAL);
    // Each server says which it is.
    for n in [1, 2] {
        for (cluster, name) in [(&a, "A"), (&b, "B"), (&reading, "reading")] {
            cluster
                .run_sql(GLOBAL, &format!("CREATE DATABASE walk_{n}"))
                .await;
            cluster
                .run_sql(
                    GLOBAL,
                    &format!("ALTER DATABASE walk_{n} SET ekbatan_test.server = '{name}'"),
                )
                .await;
        }
    }
    reading
        .run_sql(
            GLOBAL,
            "ALTER SYSTEM SET default_transaction_read_only = on",
        )
        .await;
    reading.run_sql(GLOBAL, "SELECT pg_reload_conf()").await;

    // A first host without the database: the walk ends there.
    a.run_sql(GLOBAL, "CREATE DATABASE only_on_a").await;
    let (counted, seen) = {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(AtomicU32::new(0));
        let (counter, target) = (seen.clone(), address_of(&a));
        let server = tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                counter.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    if let Ok(mut server) = tokio::net::TcpStream::connect(target).await {
                        let _ = tokio::io::copy_bidirectional(&mut socket, &mut server).await;
                    }
                });
            }
        });
        ((port, server), seen)
    };
    let config = DataSourceConfig {
        url: format!(
            "postgres://127.0.0.1:{},127.0.0.1:{}/only_on_a",
            address_of(&b).port(),
            counted.0
        ),
        ..base.clone()
    };
    let app = app_sees(&config, "current_database()").await.unwrap_err();
    let migrator = Migrator::migrate(&config, [a.migrations()])
        .await
        .unwrap_err();
    for failed in [app.to_string(), migrator.to_string()] {
        assert!(
            failed.contains(
                "connecting stopped at host 1: its server was reached but the connection \
                 failed, so the host after it was not tried (as with libpq): host 1 - db error: \
                 FATAL: database \"only_on_a\" does not exist"
            ),
            "{failed}"
        );
    }
    assert_eq!(
        seen.load(Ordering::SeqCst),
        0,
        "the host after it was tried"
    );
    counted.1.abort();
    println!(
        "a first host without the database: the app and the migrator stopped there, the live \
         host after it untried ({app})"
    );

    // localhost's first address starting up, or only reading: the next host, not the name's
    // second address.
    let addresses = localhost_addresses().await;
    for (n, first, properties) in [
        (1, FirstAddress::StartingUp, &[][..]),
        (
            2,
            FirstAddress::LeadsTo(address_of(&reading)),
            &[("target_session_attrs", "read-write")],
        ),
    ] {
        let (port, servers) = name_with_two_addresses(&addresses, first, address_of(&a)).await;
        let config = DataSourceConfig {
            url: format!(
                "postgres://localhost:{port},127.0.0.1:{}/walk_{n}",
                address_of(&b).port()
            ),
            data_source_properties: properties
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            ..base.clone()
        };
        let which = "current_setting('ekbatan_test.server')";
        let app = app_sees(&config, which).await.unwrap();
        let migrator = migrator_saw(&config, which, &format!("walk-{n}"))
            .await
            .unwrap();
        for server in servers {
            server.abort();
        }
        assert_eq!((app.as_str(), migrator.as_str()), ("B", "B"), "{first:?}");
        println!(
            "localhost's first address {first:?}, its second server A, then host B: the app and \
             the migrator went on to B, as libpq does"
        );
    }
    no_password_logged();
}

/// db-scheduler's connections come from the app's pool: its jobs run on a URL whose first host
/// is dead, as do the migrations that make its table.
#[tokio::test(flavor = "multi_thread")]
async fn the_jobs_run_on_a_url_whose_first_host_is_dead() {
    capture_logs();
    let cluster = start(Dialect::Postgres).await;
    let base = cluster.config(GLOBAL);
    let config = DataSourceConfig {
        url: format!(
            "postgres://127.0.0.1:1,127.0.0.1:{}/postgres",
            port_of(&base.url)
        ),
        ..base
    };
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
        "a URL whose first host is dead: the migrations made scheduled_tasks, and a 200 ms job \
         ran {runs} times in 2 s on db-scheduler"
    );
}

/// A job that counts its runs.
struct Counting {
    schedule: FixedDelay,
    runs: Arc<AtomicU32>,
}

impl AsyncDistributedJob for Counting {
    fn name(&self) -> String {
        "counting-on-two-hosts".to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(self.schedule)
    }

    async fn execute(&self, _: &ExecutionContext) -> Result<(), Error> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// A `key=value` string carrying the login: tokio-postgres read its `user` and `password` and
/// logged in with them. Now refused before connecting, by the app and the migrator, as a URL's
/// login is, pointing to username and password; the password shows nowhere. The same login in
/// `username` and `password` logs in.
#[tokio::test(flavor = "multi_thread")]
async fn a_login_inside_a_connection_string_is_refused() {
    capture_logs();
    let cluster = start(Dialect::Postgres).await;
    cluster
        .run_sql(
            GLOBAL,
            &format!("CREATE ROLE wallet_app LOGIN PASSWORD '{PASSWORD}'"),
        )
        .await;
    let port = port_of(&cluster.config(GLOBAL).url);
    let given = DataSourceConfig {
        username: Some("wallet_app".to_owned()),
        password: Some(PASSWORD.to_owned()),
        ..DataSourceConfig::new(
            Dialect::Postgres,
            format!("host=127.0.0.1 port={port} dbname=postgres"),
            2,
        )
    };
    assert_eq!(
        app_sees(&given, "current_user::text").await.unwrap(),
        "wallet_app"
    );
    println!("the login in username and password, a key=value string as the URL: logged in");
    for (inside, expected) in [
        (
            format!("user=wallet_app password={PASSWORD}"),
            "The URL carries the login user (its 'user' setting) - set username instead; the \
             login password (its 'password' setting) - set password instead",
        ),
        (
            format!("password='{PASSWORD}'"),
            "The URL carries the login password (its 'password' setting). Set password instead",
        ),
        (
            "USER=wallet_app".to_owned(),
            "The URL carries the login user (its 'USER' setting). Set username instead",
        ),
    ] {
        let config = DataSourceConfig::new(
            Dialect::Postgres,
            format!("host=127.0.0.1,127.0.0.1 port=1,{port} dbname=postgres {inside}"),
            2,
        );
        let app = app_sees(&config, "current_user::text").await.unwrap_err();
        let migrator = Migrator::migrate(&config, [cluster.migrations()])
            .await
            .unwrap_err();
        for shown in [
            app.to_string(),
            format!("{app:?}"),
            migrator.to_string(),
            format!("{migrator:?}"),
            format!("{config:?}"),
        ] {
            assert!(!shown.contains(PASSWORD), "the password is shown");
            assert!(
                shown.contains("redacted") || shown.contains(expected),
                "{shown}"
            );
        }
        assert!(matches!(app, Error::Config(_)), "{app}");
        println!("a key=value string carrying the login: the app and the migrator refused ({app})");
    }
    no_password_logged();
}

/// An `@` after the host part is part of a value, as libpq and Java's driver read it: given to
/// tokio-postgres as written, it read the text before it as a login and went to a host named
/// after it (`work`).
#[tokio::test(flavor = "multi_thread")]
async fn an_at_after_the_host_ends_no_login() {
    capture_logs();
    let cluster = start(Dialect::Postgres).await;
    let base = cluster.config(GLOBAL);
    let config = DataSourceConfig {
        url: format!("{}?application_name=me@work", base.url),
        ..base
    };
    let name = "current_setting('application_name')";
    let app = app_sees(&config, name).await.unwrap();
    let migrator = migrator_saw(&config, name, "at-in-a-value").await.unwrap();
    assert_eq!((app.as_str(), migrator.as_str()), ("me@work", "me@work"));
    println!(
        "?application_name=me@work: the app's session and the migrator's are named me@work, on \
         the URL's host"
    );
}
