//! The modules schemagen generated from the awkward schema of each database
//! (`migrations/<database>`).

pub mod postgres {
    include!(concat!(env!("OUT_DIR"), "/postgres.rs"));
}

pub mod mysql {
    include!(concat!(env!("OUT_DIR"), "/mysql.rs"));
}

pub mod mariadb {
    include!(concat!(env!("OUT_DIR"), "/mariadb.rs"));
}

pub mod sqlite {
    include!(concat!(env!("OUT_DIR"), "/sqlite.rs"));
}

/// The app's own type for PostgreSQL's `wallet_kind` enum, which schemagen keeps as its text: a
/// converter from that text (`build.rs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalletKind(pub String);

impl From<String> for WalletKind {
    fn from(text: String) -> WalletKind {
        WalletKind(text)
    }
}

impl From<WalletKind> for String {
    fn from(kind: WalletKind) -> String {
        kind.0
    }
}
