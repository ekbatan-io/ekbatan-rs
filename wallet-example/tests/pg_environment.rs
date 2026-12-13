//! libpq's environment and `.pgpass` on PostgreSQL: what the config leaves out, the app's
//! connections and the migrator's (made by the same code) fill in as libpq does for psql and
//! Python, and as Java's driver does with `.pgpass`.
//!
//! One test in this binary: it sets environment variables, which every thread of the process
//! sees.

mod common;

use std::path::{Path, PathBuf};

use common::{GLOBAL, start};
use diesel::sql_types::Text;
use ekbatan::migration::Migrator;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect};

async fn app_sees(config: &DataSourceConfig, sql: &str) -> Result<String, ekbatan::Error> {
    let provider = ConnectionProvider::from_config(config)?;
    let value = provider
        .db()
        .get_result::<String, _>(diesel::select(diesel::dsl::sql::<Text>(sql)))
        .await;
    provider.close().await;
    value
}

/// Each call adds one migration that records `sql` in the migrator's own session, and runs them.
struct MigratorSessions(Vec<String>);

impl MigratorSessions {
    async fn saw(&mut self, config: &DataSourceConfig, sql: &str) -> Result<String, String> {
        self.0.push(sql.to_owned());
        let dir: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR")).join("pg-environment");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (n, sql) in self.0.iter().enumerate() {
            let n = n + 1;
            std::fs::write(
                dir.join(format!("V{n}__session_{n}.sql")),
                format!("CREATE TABLE migrator_session_{n} AS SELECT {sql} AS seen;"),
            )
            .unwrap();
        }
        let n = self.0.len();
        match Migrator::migrate(config, [dir]).await {
            Ok(_) => Ok(
                app_sees(config, &format!("(SELECT seen FROM migrator_session_{n})"))
                    .await
                    .unwrap(),
            ),
            Err(error) => {
                self.0.pop();
                Err(error.to_string())
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_app_and_the_migrator_read_libpqs_environment_alike() {
    let cluster = start(Dialect::Postgres).await;
    let mut config = cluster.config(GLOBAL);
    config.password = None;
    let port = config
        .url
        .rsplit_once(':')
        .unwrap()
        .1
        .split('/')
        .next()
        .unwrap()
        .to_owned();
    let mut migrator = MigratorSessions(Vec::new());

    // 1. PGPASSWORD logs in, PGAPPNAME names the session: for both.
    // SAFETY: the only test in this binary; nothing else reads the environment meanwhile.
    unsafe {
        std::env::set_var("PGPASSWORD", "postgres");
        std::env::set_var("PGAPPNAME", "from-pgappname");
    }
    let name = "current_setting('application_name')";
    let app = app_sees(&config, name).await.unwrap();
    let migration = migrator.saw(&config, name).await.unwrap();
    assert_eq!(
        (app.as_str(), migration.as_str()),
        ("from-pgappname", "from-pgappname")
    );
    // A property wins over the environment.
    config.data_source_properties = vec![("application_name".to_owned(), "from-config".to_owned())];
    assert_eq!(app_sees(&config, name).await.unwrap(), "from-config");
    assert_eq!(migrator.saw(&config, name).await.unwrap(), "from-config");
    config.data_source_properties.clear();
    println!("1. PGPASSWORD and PGAPPNAME: both logged in, both sessions named from-pgappname");

    // 2. Without PGPASSWORD, a .pgpass line for this host, port and user logs in: for both.
    let pgpass = Path::new(env!("CARGO_TARGET_TMPDIR")).join("pgpass-for-the-test");
    let write_pgpass = |password: &str| {
        std::fs::write(
            &pgpass,
            format!("# another server\nelsewhere:5432:*:postgres:nope\n127.0.0.1:{port}:*:postgres:{password}\n"),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&pgpass, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    };
    write_pgpass("postgres");
    // SAFETY: as above.
    unsafe {
        std::env::remove_var("PGPASSWORD");
        std::env::remove_var("PGAPPNAME");
        std::env::set_var("PGPASSFILE", &pgpass);
    }
    let user = "current_user::text";
    assert_eq!(app_sees(&config, user).await.unwrap(), "postgres");
    assert_eq!(migrator.saw(&config, user).await.unwrap(), "postgres");
    println!("2. .pgpass (PGPASSFILE): both logged in as postgres");

    // 3. A wrong password there: both refused.
    write_pgpass("Wrong-Pgpass-55");
    let app = app_sees(&config, user).await.unwrap_err().to_string();
    let migration = migrator.saw(&config, user).await.unwrap_err();
    for refused in [&app, &migration] {
        assert!(
            refused.contains("password authentication failed"),
            "{refused}"
        );
        assert!(!refused.contains("Wrong-Pgpass-55"), "{refused}");
    }
    println!("3. a wrong .pgpass password: both refused ({app})");

    // 4. PGSSLMODE=require on a server without TLS: both refuse to go on unencrypted.
    write_pgpass("postgres");
    // SAFETY: as above.
    unsafe { std::env::set_var("PGSSLMODE", "require") };
    let app = app_sees(&config, user).await.unwrap_err().to_string();
    let migration = migrator.saw(&config, user).await.unwrap_err();
    assert!(app.contains("TLS"), "{app}");
    assert!(migration.contains("does not support TLS"), "{migration}");
    // SAFETY: as above.
    unsafe { std::env::remove_var("PGSSLMODE") };
    assert_eq!(app_sees(&config, user).await.unwrap(), "postgres");
    println!("4. PGSSLMODE=require on a server without TLS: both refused ({app})");

    // 5. Several hosts: each host's own .pgpass line, as libpq looks one up for each. The first
    //    host, where nothing listens, has a line with another password; the second, the server,
    //    its own. With the first host's line used for every host, the server refused it.
    std::fs::write(
        &pgpass,
        format!(
            "127.0.0.1:1:*:postgres:Dead-Host-Pgpass-31\n127.0.0.1:{port}:*:postgres:postgres\n"
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&pgpass, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let in_settings = DataSourceConfig {
        data_source_properties: vec![
            ("host".to_owned(), "127.0.0.1,127.0.0.1".to_owned()),
            ("port".to_owned(), format!("1,{port}")),
        ],
        ..config.clone()
    };
    let in_url = DataSourceConfig {
        url: format!("postgres://127.0.0.1:1,127.0.0.1:{port}/postgres"),
        ..config.clone()
    };
    for (case, two_hosts) in [
        ("in the host and port settings", in_settings),
        ("in the URL", in_url),
    ] {
        let app = app_sees(&two_hosts, user).await;
        let migration = migrator.saw(&two_hosts, user).await;
        for shown in [format!("{app:?}"), format!("{migration:?}")] {
            assert!(!shown.contains("Dead-Host-Pgpass-31"), "{shown}");
        }
        assert_eq!(
            (app.unwrap().as_str(), migration.unwrap().as_str()),
            ("postgres", "postgres"),
            "{case}"
        );
        println!(
            "5. two hosts {case}, the first dead, each with its own .pgpass line: both logged in \
             to the second with its line"
        );
    }
    // SAFETY: as above.
    unsafe { std::env::remove_var("PGPASSFILE") };
}
