//! Configuration: Java's `io.ekbatan.core.config`.
//!
//! - `DataSourceConfig`: how to reach one database, its pool sizes, driver settings.
//! - `ShardingConfig` / `EkbatanConfig`: Java's `ekbatan:` section, read from a tree or from a
//!   YAML, TOML or JSON file.

mod data_source;
mod files;
mod sharding;

pub use data_source::{DataSourceConfig, MYSQL_PROPERTIES, POSTGRES_PROPERTIES, SQLITE_PROPERTIES};
pub(crate) use data_source::{
    MYSQL_TLS_SWITCHES, POSTGRES_SSL_MODES, conninfo_pieces, decoded, os_user, url_encoded,
    url_hosts, url_settings, with_query,
};
pub(crate) use sharding::snake_key;
pub use sharding::{
    EkbatanConfig, ShardGroupConfig, ShardMemberConfig, ShardingConfig, canonical_key,
};
