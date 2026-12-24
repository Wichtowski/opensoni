//! What OpenSoni does with the rest of the desktop, on Linux.
//!
//! Each feature is opt-in and splits into plain logic that tests can drive with
//! made-up events and a thin layer that talks to the desktop.
#![cfg(target_os = "linux")]

pub mod automation;
mod bus;
pub mod config;
pub mod foreground;
pub mod headphones;
pub mod pipewire;
pub mod profiles;
pub mod store;

#[cfg(test)]
mod private_bus;
