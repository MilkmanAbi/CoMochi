//! The platform-neutral heart of CoMochi.
//!
//! | Module | Does |
//! |---|---|
//! | [`model`], [`compact`], [`render`], [`refs`], [`memory`] | Turn an accessibility tree into short text with stable refs and versioned deltas |
//! | [`engine`] | Carries out the API calls through a [`platform::Platform`] |
//! | [`steps`] | The action language |
//! | [`behaviour`] | What each [`comochi_proto::Mode`] allows |
//! | [`policy`], [`approval`], [`config`] | Which apps may be used, and who decides |
//! | [`access`] | Tools for the person: hearing a window, reaching things, colours |
//! | [`ledger`] | What was done lately, for the person to check |
//! | [`awake`] | Keeping the computer awake, and undoing what that changed |
//! | [`separate`] | The agent's own desktop, as the engine sees it |
//! | [`platform`] | What an operating system backend has to provide for windows |

pub mod access;
pub mod approval;
pub mod assist;
pub mod audit;
pub mod awake;
pub mod behaviour;
pub mod compact;
pub mod config;
pub mod engine;
pub mod find;
pub mod guide;
pub mod launch;
pub mod ledger;
pub mod memory;
pub mod model;
pub mod notify;
pub mod phrase;
pub mod picture;
pub mod platform;
pub mod policy;
pub mod present;
pub mod refs;
pub mod render;
pub mod separate;
pub mod steps;

pub use engine::{Backends, Engine, Setup};
pub use memory::{Memory, Observation, Query, Target};
pub use model::{Actions, Flags, Node, Rect, Role};
