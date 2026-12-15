//! System and session power actions.

mod windows;

pub use windows::{hibernate, lock, restart, shutdown, signout, sleep};
