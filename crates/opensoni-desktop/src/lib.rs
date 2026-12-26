//! What OpenSoni does with the rest of the desktop, on Linux.
//!
//! Each feature is opt-in and splits into plain logic that tests can drive with
//! made-up events and a thin layer that talks to the desktop.
#![cfg(target_os = "linux")]

mod actions;
mod apps;
pub mod automation;
mod bluez;
mod bus;
pub mod config;
pub mod foreground;
mod gestures;
pub mod headphones;
pub mod listening;
mod media;
mod microphone;
pub mod pipewire;
pub mod profiles;
pub mod signals;
pub mod store;
mod wear;

#[cfg(test)]
mod private_bus;
#[cfg(test)]
mod testing;
