//! Java's `DataSourceConfigCredentialsTest`, `DataSourceConfigUrlCredentialsTest` and
//! `JdbcUrlCredentialsTest` (ekbatan-core): who logs in, the driver's extra settings, and a URL
//! that must carry no login and no secret.
//!
//! Java's URLs are JDBC URLs; each case is written in Rust's forms (`postgres://`, `mysql://`,
//! `mariadb://`) where there is one. Java's cases for JDBC-only forms (CData's `Server=...;`,
//! DataDirect's, MySQL's `address=(...)` lists, wrapper drivers) have no Rust form and are "n/a"
//! in docs/JAVA-TESTS-LEDGER.md. Java's check points to its builder (`password(...)`); Rust's
//! names its fields ("Set password instead").

use ekbatan::{DataSourceConfig, Dialect, EkbatanConfig, Error, ShardIdentifier};
use serde_json::{Value, json};

const SECRET: &str = "Zq7s3cret";

/// The config built from `url` with Java's login (`configFor`), validated.
fn config_for(url: &str) -> Result<DataSourceConfig, Error> {
    let mut config = DataSourceConfig::from_url(url, 10)?;
    config.username = Some("app".to_owned());
    config.password = Some("the-real-one".to_owned());
    config.validate()?;
    Ok(config)
}

fn refused(url: &str) -> String {
    match config_for(url) {
        Err(Error::Config(message)) => message,
        other => panic!("{url}: expected Error::Config, got {other:?}"),
    }
}

/// A datasource read from a config tree with these data source properties.
fn with_properties(url: &str, properties: Value) -> Result<DataSourceConfig, Error> {
    let tree = json!({ "ekbatan": { "sharding": {
        "default-shard": { "group": 0, "member": 0 },
        "groups": [{ "group": 0, "name": "g", "members": [{ "member": 0, "configs": {
            "primary-config": {
                "url": url,
                "username": "app",
                "data-source-properties": properties
            }
        }}]}]
    }}});
    EkbatanConfig::from_tree_with_env(&tree, &|_| None).map(|config| {
        config
            .sharding
            .unwrap()
            .member(ShardIdentifier::DEFAULT)
            .unwrap()
            .primary_config()
            .clone()
    })
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
        .collect()
}

const AT: &str = "ekbatan.sharding.groups[0].members[0].configs.primary_config";

mod data_source_config_credentials_test {
    use super::*;

    const URL: &str = "postgres://db1:5432/orders";

    #[test]
    fn username_and_password_may_both_be_left_out() {
        let config = DataSourceConfig::from_url(URL, 10).unwrap();
        config.validate().unwrap();

        assert_eq!(config.username, None);
        assert_eq!(config.password, None);
    }

    #[test]
    fn a_blank_username_is_refused_not_taken_as_none() {
        for blank in ["", " ", "\t"] {
            let mut config = DataSourceConfig::from_url(URL, 10).unwrap();
            config.username = Some(blank.to_owned());
            match config.validate() {
                Err(Error::Config(message)) => assert_eq!(
                    message,
                    "username cannot be empty; leave it out when the driver supplies the user"
                ),
                other => panic!("{blank:?}: expected Error::Config, got {other:?}"),
            }
        }
    }

    #[test]
    fn the_empty_string_stays_a_valid_password() {
        let mut config = DataSourceConfig::from_url(URL, 10).unwrap();
        config.username = Some("root".to_owned());
        config.password = Some(String::new());
        config.validate().unwrap();

        assert_eq!(config.password.as_deref(), Some(""));
    }

    /// Java's names are pgjdbc's; these are tokio-postgres's. In code the properties are a list,
    /// kept as given. From a config file: names as written and values as text, but the order is
    /// the names' sorted order, not the file's, and a boolean is written as tokio-postgres reads a
    /// switch, "1" (Java keeps the order and "true"): this case differs.
    #[test]
    fn driver_settings_are_kept_exactly_as_written() {
        let mut config = DataSourceConfig::from_url(URL, 10).unwrap();
        config.username = Some("app".to_owned());
        config.data_source_properties = pairs(&[
            ("options", "-c search_path=orders"),
            ("application_name", "orders"),
            ("keepalives", "1"),
        ]);
        config.validate().unwrap();
        assert_eq!(
            config.data_source_properties,
            pairs(&[
                ("options", "-c search_path=orders"),
                ("application_name", "orders"),
                ("keepalives", "1"),
            ])
        );

        let read = with_properties(
            URL,
            json!({ "options": "-c search_path=orders", "application_name": "orders", "keepalives": true }),
        )
        .unwrap();
        assert_eq!(
            read.data_source_properties,
            pairs(&[
                ("application_name", "orders"),
                ("keepalives", "1"),
                ("options", "-c search_path=orders"),
            ])
        );
    }

    /// Differs: Java says "nested block" and names the setting as it was meant, "ha.enableJMX";
    /// Rust names the block's key and asks whether a dotted name was split.
    #[test]
    fn a_nested_block_is_refused_with_a_hint() {
        match with_properties(URL, json!({ "ha": { "enableJMX": "true" } })) {
            Err(Error::Config(message)) => assert_eq!(
                message,
                format!(
                    "{AT}.data_source_properties.ha must be a single value: no driver setting \
                     holds a map or a list (a dotted name split by mistake?)"
                )
            ),
            other => panic!("expected Error::Config, got {other:?}"),
        }
    }

    /// Java's names, each refused, its value never shown; Rust's message names the setting it
    /// would win over, in Rust's spelling.
    #[test]
    fn the_login_cannot_hide_among_the_driver_settings() {
        for (name, instead) in [
            ("user", "username"),
            ("password", "password"),
            ("USER", "username"),
            ("Password", "password"),
        ] {
            match with_properties(URL, json!({ name: SECRET })) {
                Err(Error::Config(message)) => {
                    assert_eq!(
                        message,
                        format!(
                            "{AT}: '{name}' does not belong in data_source_properties, where it \
                             would silently win over {instead}; set {instead} instead"
                        )
                    );
                    assert!(!message.contains(SECRET), "{message}");
                }
                other => panic!("{name}: expected Error::Config, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_driver_setting_must_be_a_single_value() {
        match with_properties(URL, json!({ "sslpassword": ["a", "b"] })) {
            Err(Error::Config(message)) => {
                assert!(message.contains("single value"), "{message}");
                assert!(!message.contains("a, b"), "{message}");
            }
            other => panic!("expected Error::Config, got {other:?}"),
        }
    }
}

mod data_source_config_url_credentials_test {
    use super::*;

    const WHY: &str = ": a URL is logged and repeated where user names and secrets must never \
                       be. The URL is not repeated here.";

    #[test]
    fn refuses_the_login_password_and_points_to_password() {
        for (url, name) in [
            (
                format!("postgres://db1:5432/orders?password={SECRET}"),
                "password",
            ),
            (
                format!(
                    "postgres://db1:5432/orders?sslmode=require&password={SECRET}&application_name=x"
                ),
                "password",
            ),
            (
                format!("mysql://db1:3306/orders?PASSWORD={SECRET}"),
                "PASSWORD",
            ),
            (
                format!("mariadb://db1:3306/orders?Password={SECRET}"),
                "Password",
            ),
        ] {
            let message = refused(&url);
            assert_eq!(
                message,
                format!(
                    "The URL carries the login password (its '{name}' setting). Set password \
                     instead{WHY}"
                )
            );
            assert!(!message.contains(SECRET) && !message.contains("db1"));
        }
    }

    /// Java's fourth URL is the Secrets Manager driver's, which Rust doesn't have.
    #[test]
    fn refuses_the_login_user_and_points_to_username() {
        for (url, name) in [
            ("postgres://db1:5432/orders?user=orders_app", "user"),
            (
                "mysql://db1:3306/orders?sslmode=required&User=orders_app",
                "User",
            ),
            ("mariadb://db1:3306/orders?USER=orders_app", "USER"),
        ] {
            let message = refused(url);
            assert_eq!(
                message,
                format!(
                    "The URL carries the login user (its '{name}' setting). Set username \
                     instead{WHY}"
                )
            );
            assert!(!message.contains("orders_"));
        }
    }

    /// Differs: Java points each to data-source-properties; Rust's drivers read none of these,
    /// so Rust says to remove it. `azure.clientSecret` is not on Rust's list of secrets: it is
    /// refused as a setting PostgreSQL's driver doesn't read, its value not shown. Java's two
    /// AWS wrapper URLs have no Rust form.
    #[test]
    fn refuses_any_other_secret_and_points_to_data_source_properties() {
        for (url, name) in [
            (
                format!("postgres://db1:5432/orders?sslpassword={SECRET}"),
                "sslpassword",
            ),
            (
                format!("mysql://db1:3306/orders?password1={SECRET}"),
                "password1",
            ),
            (
                format!("mysql://db1:3306/orders?clientCertificateKeyStorePassword={SECRET}"),
                "clientCertificateKeyStorePassword",
            ),
            (
                format!("mariadb://db1:3306/orders?trustStorePassword={SECRET}"),
                "trustStorePassword",
            ),
            (
                format!("mariadb://db1:3306/orders?credentialType=AWS-IAM&secretKey={SECRET}"),
                "secretKey",
            ),
        ] {
            let message = refused(&url);
            assert_eq!(
                message,
                format!("The URL carries a secret (its '{name}' setting). Remove it{WHY}")
            );
            assert!(!message.contains(SECRET));
        }
        let message = refused(&format!(
            "postgres://db1:5432/orders?azure.clientSecret={SECRET}"
        ));
        assert!(
            message.starts_with(
                "data_source_properties 'azure.clientSecret' is not a setting read for PostgreSQL"
            ),
            "{message}"
        );
        assert!(!message.contains(SECRET));
    }

    /// Differs: none of these is on Rust's list (they belong to Java's AWS wrapper and Azure
    /// plugins), so each is refused as a setting the driver doesn't read, not as a user name.
    #[test]
    fn refuses_any_other_user_name_and_points_to_data_source_properties() {
        for (url, name, database) in [
            (
                "postgres://db1:5432/orders?idpUsername=jane@example.com",
                "idpUsername",
                "PostgreSQL",
            ),
            (
                "mysql://db1:3306/orders?dbUser=jane",
                "dbUser",
                "MySQL and MariaDB",
            ),
            (
                "postgres://db1:5432/orders?azure.username=jane@example.com",
                "azure.username",
                "PostgreSQL",
            ),
        ] {
            let message = refused(url);
            assert!(
                message.starts_with(&format!(
                    "data_source_properties '{name}' is not a setting read for {database}"
                )),
                "{message}"
            );
            assert!(!message.contains("jane"), "{message}");
        }
    }

    #[test]
    fn refuses_a_user_and_password_before_an_at_sign() {
        for url in [
            format!("mysql://app:{SECRET}@db1:3306/orders"),
            format!("mariadb://app:{SECRET}@db1:3306/orders"),
        ] {
            let message = refused(&url);
            assert_eq!(
                message,
                format!(
                    "The URL carries a user name and a password before an '@'. Set username and \
                     password instead{WHY}"
                )
            );
            assert!(!message.contains(SECRET));
        }
    }

    /// The URL's text is read, whatever a driver would report: two hosts, a password.
    #[test]
    fn refuses_a_password_the_driver_itself_does_not_report() {
        let message = refused(&format!("mysql://h1:3306,h2:3306/orders?password={SECRET}"));
        assert!(message.contains("carries the login password"), "{message}");
        assert!(!message.contains(SECRET));
    }

    /// Differs: pgjdbc reads a service file a URL names, so Java takes `service=`;
    /// tokio-postgres reads no service file, and Rust refuses the setting.
    #[test]
    fn accepts_a_url_whose_password_the_driver_takes_from_a_file() {
        let message = refused("postgres://db1:5432/orders?service=orders");
        assert!(
            message.starts_with(
                "data_source_properties 'service' is not a setting read for PostgreSQL"
            ),
            "{message}"
        );
    }

    /// Differs: Java's check names the setting as a secret; `ssl.key.password` is pgjdbc-ng's,
    /// not on Rust's list, and is refused as a setting PostgreSQL's driver doesn't read.
    #[test]
    fn checks_a_url_whose_driver_is_not_on_the_classpath() {
        let message = refused(&format!(
            "postgres://db1:5432/orders?ssl.key.password={SECRET}"
        ));
        assert!(
            message.starts_with(
                "data_source_properties 'ssl.key.password' is not a setting read for PostgreSQL"
            ),
            "{message}"
        );
        assert!(!message.contains(SECRET));
    }

    /// Rust's forms of Java's URLs are accepted with the login set, but the URL kept is not the
    /// one given: its settings move to `data_source_properties` and `mariadb://` is kept as
    /// `mysql://` (the dialect stays MariaDB). Java's three MySQL Connector/J settings whose names
    /// hold "password" are refused here as settings mysql_async doesn't read (differs).
    #[test]
    fn accepts_a_url_without_a_user_name_or_a_secret() {
        for (url, kept, properties) in [
            (
                "postgres://db1:5432/orders",
                "postgres://db1:5432/orders",
                vec![],
            ),
            (
                "postgres://db1:5432/orders?sslmode=require&application_name=x",
                "postgres://db1:5432/orders",
                pairs(&[("sslmode", "require"), ("application_name", "x")]),
            ),
            (
                "mysql://db1:3306/orders?sslmode=required",
                "mysql://db1:3306/orders",
                pairs(&[("sslmode", "required")]),
            ),
            (
                "mysql://h1:3306,h2:3306/orders",
                "mysql://h1:3306,h2:3306/orders",
                vec![],
            ),
            (
                "mariadb://db1:3306/orders",
                "mysql://db1:3306/orders",
                vec![],
            ),
            ("mariadb://h1,h2/orders", "mysql://h1,h2/orders", vec![]),
        ] {
            let config = config_for(url).unwrap_or_else(|e| panic!("{url}: {e}"));
            assert_eq!(config.url, kept, "{url}");
            assert_eq!(config.data_source_properties, properties, "{url}");
            assert_eq!(config.username.as_deref(), Some("app"));
            assert_eq!(config.password.as_deref(), Some("the-real-one"));
        }
        assert_eq!(
            config_for("mariadb://db1:3306/orders").unwrap().dialect,
            Dialect::MariaDb
        );
        for (url, name) in [
            (
                "mysql://db1:3306/orders?disconnectOnExpiredPasswords=false",
                "disconnectOnExpiredPasswords",
            ),
            (
                "mysql://db1:3306/orders?passwordCharacterEncoding=UTF-8",
                "passwordCharacterEncoding",
            ),
            (
                "mariadb://db1:3306/orders?disconnectOnExpiredPasswords=false",
                "disconnectOnExpiredPasswords",
            ),
        ] {
            assert!(
                refused(url).starts_with(&format!(
                    "data_source_properties '{name}' is not a setting read for MySQL and MariaDB"
                )),
                "{url}"
            );
        }
    }
}

mod jdbc_url_credentials_test {
    use super::*;

    const WHY: &str = ": a URL is logged and repeated where user names and secrets must never \
                       be. The URL is not repeated here.";

    fn accepted(url: &str) {
        config_for(url).unwrap_or_else(|e| panic!("{url}: {e}"));
    }

    #[test]
    fn a_user_and_password_before_an_at_sign_are_refused() {
        for url in [
            format!("mysql://app:{SECRET}@db1:3306/orders"),
            format!("mysql://app:{SECRET}@h1:3306,app:{SECRET}@h2:3306/orders"),
            format!("mysql://app@h1:3306,app:{SECRET}@h2:3306/orders"),
            format!("mariadb://app:{SECRET}@db1:3306/orders"),
            format!("postgres://app:{SECRET}@db1:5432/orders"),
        ] {
            let message = refused(&url);
            assert_eq!(
                message,
                format!(
                    "The URL carries a user name and a password before an '@'. Set username and \
                     password instead{WHY}"
                ),
                "{url}"
            );
            assert!(!message.contains(SECRET) && !message.contains("app"));
        }
    }

    #[test]
    fn a_user_before_an_at_sign_is_refused() {
        for url in [
            "mysql://app@db1:3306/orders",
            "mysql://h1:3306,app@h2:3306/orders",
            "mysql://app@db1",
        ] {
            let message = refused(url);
            assert_eq!(
                message,
                format!("The URL carries a user name before an '@'. Set username instead{WHY}"),
                "{url}"
            );
            assert!(!message.contains("app"));
        }
    }

    #[test]
    fn a_password_without_a_user_before_an_at_sign_is_refused() {
        for url in [
            format!("mysql://:{SECRET}@db1:3306/orders"),
            format!("mysql://h1:3306,:{SECRET}@h2:3306/orders"),
        ] {
            let message = refused(&url);
            assert_eq!(
                message,
                format!("The URL carries a password before an '@'. Set password instead{WHY}"),
                "{url}"
            );
            assert!(!message.contains(SECRET));
        }
    }

    /// Java's MySQL `address=(...)` form has no Rust form; its `sslrootcert=file://...` is a
    /// path here.
    #[test]
    fn an_at_sign_outside_the_host_part_is_not_a_user() {
        for url in [
            "mysql://@db1:3306/orders",
            "mysql://:@db1:3306/orders",
            "postgres://db1:5432/orders?application_name=team@orders",
            "postgres://db1:5432/team@orders",
            "postgres://db1/orders?sslrootcert=/certs/team@host/root.crt",
            "postgres://[::1]:5432/orders",
        ] {
            accepted(url);
        }
    }

    /// The URLs of Java's list that have a Rust form.
    #[test]
    fn a_url_without_a_user_name_or_a_secret_is_accepted() {
        for url in [
            "postgres://orders-db.internal:5432/orders?sslmode=verify-full\
             &sslcert=/run/secrets/db/client.crt&sslkey=/run/secrets/db/client.pk8",
            "postgres://db1/orders?options=-c%20statement_timeout=30000",
            "mysql://h1:3306,h2:3306/orders",
            "postgres://db1/user",
            "mysql://db1/password",
        ] {
            accepted(url);
        }
    }

    /// The URLs of Java's list that have a Rust form.
    #[test]
    fn a_watched_word_outside_a_setting_is_not_a_setting() {
        for url in [
            "postgres://password:5432/user",
            "mysql://user:3306,password:3307/orders",
            "postgres://db1/password?application_name=user",
            "postgres://db1/orders?application_name=svc,user=batch",
            "postgres://db1/orders?application_name=a;password=x",
            "postgres://db1/orders?application_name=what?user=x",
            "postgres://db1/orders?options=-c%20user=batch",
        ] {
            accepted(url);
        }
    }

    /// Differs by the way the config is made. Kept whole in a PostgreSQL URL
    /// (`DataSourceConfig::new`), a login setting with no value is taken, as in Java; through
    /// `from_url`, as a config file makes it, the URL's settings become data source properties,
    /// where `user` and `password` are refused whatever their value. On MySQL the URL's `user`
    /// is refused either way, as a URL setting mysql_async doesn't read.
    #[test]
    fn a_setting_with_no_value_carries_nothing_and_is_accepted() {
        for (url, refused_name, instead) in [
            ("postgres://db1/orders?password=", "password", "password"),
            ("postgres://db1/orders?user=&password=", "user", "username"),
            ("postgres://db1/orders?password", "password", "password"),
            ("mysql://db1/orders?user", "user", "username"),
        ] {
            assert_eq!(
                refused(url),
                format!(
                    "'{refused_name}' does not belong in data_source_properties, where it would \
                     silently win over {instead}; set {instead} instead"
                ),
                "{url}"
            );
        }
        for url in [
            "postgres://db1/orders?password=",
            "postgres://db1/orders?user=&password=",
            "postgres://db1/orders?password",
        ] {
            DataSourceConfig::new(Dialect::Postgres, url, 10)
                .validate()
                .unwrap_or_else(|e| panic!("{url}: {e}"));
        }
        let kept_whole = DataSourceConfig::new(Dialect::MySql, "mysql://db1/orders?user", 10)
            .validate()
            .unwrap_err()
            .to_string();
        assert!(
            kept_whole.starts_with(
                "invalid configuration: url's 'user' setting is not a setting read for MySQL and \
                 MariaDB"
            ),
            "{kept_whole}"
        );
    }

    /// Java's shapes in Rust's forms: sixty thousand URLs nested in one, and a password after
    /// twenty thousand settings. Each is refused in well under Java's five seconds, the
    /// password never shown.
    #[test]
    fn a_huge_or_deeply_nested_url_is_read_quickly_and_never_breaks_the_check() {
        let mut nested = String::from("mysql://");
        for i in 0..60_000 {
            nested.push_str(&format!("mysql://h{i}/d?k=v&"));
        }
        let prefixed = format!(
            "postgres://db1/orders?{}password={SECRET}",
            "k=v&".repeat(20_000)
        );
        let started = std::time::Instant::now();

        let nested_refusal = refused(&nested);
        let prefixed_refusal = refused(&prefixed);

        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert!(
            nested_refusal.starts_with("data_source_properties 'k' is not a setting read"),
            "{nested_refusal}"
        );
        assert!(
            prefixed_refusal.contains("carries the login password"),
            "{prefixed_refusal}"
        );
        assert!(!prefixed_refusal.contains(SECRET));
    }

    /// Java's alphabet and its fifty thousand tries, with a small generator of our own (Java's
    /// seed, not Java's sequence): reading the text as a URL, in `from_url` and in each dialect's
    /// `validate`, never panics, and no refusal shows the value.
    #[test]
    fn random_text_never_breaks_the_check_and_never_shows_a_value() {
        let alphabet: Vec<char> =
            "?&;()=,:@/#'\"[]% \tabcdefgPASSWORDuser0123456789jdbc:mysql:postgresql:mariadb:"
                .chars()
                .collect();
        let watched = [
            "user",
            "password",
            "passwd",
            "sslpassword",
            "keystorepassword",
            "secretkey",
            "password1",
        ];
        let mut state: u64 = 20_261_005;
        let mut next = |bound: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((state >> 33) as usize) % bound
        };
        for _ in 0..50_000 {
            let mut text = String::new();
            if next(2) == 0 {
                text.push_str("mysql://");
            }
            for _ in 0..next(100) {
                text.push(alphabet[next(alphabet.len())]);
            }
            if next(4) == 0 {
                text.push_str(watched[next(watched.len())]);
                text.push('=');
                text.push_str(SECRET);
            }
            let mut messages = Vec::new();
            if let Err(e) = DataSourceConfig::from_url(&text, 5) {
                messages.push(e.to_string());
            }
            for dialect in [Dialect::Postgres, Dialect::MySql, Dialect::MariaDb] {
                if let Err(e) = DataSourceConfig::new(dialect, text.clone(), 5).validate() {
                    messages.push(e.to_string());
                }
            }
            for message in messages {
                assert!(!message.contains(SECRET), "{text:?}: {message}");
            }
        }
    }

    /// Java's list form has no Rust form; the same settings in a query, each written twice.
    #[test]
    fn every_refused_setting_is_named_once_with_where_it_goes() {
        let message = refused(&format!(
            "mysql://db1/orders?user=app&password={SECRET}&user=app&password={SECRET}"
        ));

        assert_eq!(
            message,
            format!(
                "The URL carries the login user (its 'user' setting) - set username instead; \
                 the login password (its 'password' setting) - set password instead{WHY}"
            )
        );
        assert!(!message.contains(SECRET) && !message.contains("app"));
    }

    /// Differs: Java names all three; `idpUsername` (Java's AWS wrapper) is not on Rust's list,
    /// so Rust names the login and the secret.
    #[test]
    fn a_login_before_an_at_and_other_secrets_are_named_together() {
        let message = refused(&format!(
            "mysql://app:{SECRET}@db1:3306/orders?sslpassword={SECRET}&idpUsername=jane"
        ));

        assert_eq!(
            message,
            format!(
                "The URL carries a user name and a password before an '@' - set username and \
                 password instead; a secret (its 'sslpassword' setting) - remove it{WHY}"
            )
        );
        assert!(!message.contains(SECRET) && !message.contains("jane"));
    }

    /// Watched words inside values, escaped or not, are values: the URL is taken.
    #[test]
    fn only_names_are_read_never_values() {
        let config = config_for(
            "postgres://db1/orders?application_name=password%3Dx%26user%3Dy&options=-c%20user=app",
        )
        .unwrap();

        assert_eq!(
            config.data_source_properties,
            pairs(&[
                ("application_name", "password=x&user=y"),
                ("options", "-c user=app"),
            ])
        );
    }
}
