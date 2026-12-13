//! Configuration: Java's `io.ekbatan.core.config`.
//!
//! - `DataSourceConfig`: how to reach one database, its pool sizes, driver settings.
//! - `ShardingConfig` / `EkbatanConfig`: Java's `ekbatan:` section, read from a tree or from a
//!   YAML, TOML or JSON file.

mod data_source;
mod files;
mod sharding;

pub use data_source::{DataSourceConfig, MYSQL_PROPERTIES, POSTGRES_PROPERTIES, SQLITE_PROPERTIES};
pub(crate) use data_source::{POSTGRES_SSL_MODES, decoded, os_user, url_encoded};
pub use sharding::{
    EkbatanConfig, ShardGroupConfig, ShardMemberConfig, ShardingConfig, canonical_key,
};
