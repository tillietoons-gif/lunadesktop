//! Luna Desktop daemon crate: held input, persistent sessions,
//! crash recovery, subscriptions, cursor overlay state, metrics,
//! the socket server, and the built-in task loop.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![allow(clippy::result_large_err)]

pub mod client;
pub mod held;
pub mod server;
pub mod server_cmds;
pub mod server_conn;
pub mod state;
pub mod task;
pub mod task_types;

pub use held::HeldInput;
pub use server::DaemonServer;
pub use state::{DaemonState, RecoveryReport};
