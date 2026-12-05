//! Start here, async: one wallet's life on Ekbatan's async API (`ekbatan::aio`), awaited step by
//! step, with no server. Its blocking twin is `wallet-service-pg`. `story::run` opens a wallet,
//! deposits, reads it back, lists its events, closes it,
//! and shows a refused deposit, saying what happens at each step.

pub mod action;
pub mod model;
pub mod repository;
pub mod schema;
pub mod story;
