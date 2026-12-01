//! Luna Desktop core: platform-neutral envelope, refs, snapshots,
//! adapter trait, sessions, trace, policy, mock adapter, dispatch.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![allow(clippy::result_large_err)]

pub mod adapter;
pub mod app_skills;
pub mod args;
pub mod commands;
pub mod dispatch;
pub mod dispatch_cmds;
pub mod doctor;
pub mod dryrun;
pub mod error;
pub mod events;
pub mod groups;
pub mod groups_sandbox;
pub mod host;
pub mod leases;
pub mod metrics;
pub mod mock;
pub mod observe;
pub mod parity;
pub mod pause;
pub mod pipeline;
pub mod policy;
pub mod record;
pub mod refs;
pub mod relay_caps;
pub mod sandbox;
pub mod session;
pub mod skills;
pub mod smart;
pub mod snapshot;
pub mod state;
pub mod trace;
pub mod vision_ops;

pub use adapter::PlatformAdapter;
pub use error::{Envelope, LunaError};
