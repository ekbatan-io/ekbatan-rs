//! The repositories, one module each: its struct, its row mapping and its own queries.

mod notification_repository;
mod wallet_repository;

pub use notification_repository::NotificationRepository;
pub use wallet_repository::WalletRepository;
