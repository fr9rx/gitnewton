//! The parts of gitnewton that know nothing about any UI.
//!
//! Everything here blocks while Git works. Call it from a background thread.

pub mod act;
pub mod diff;
pub mod gh;
pub mod git;
pub mod layout;
pub mod markdown;
pub mod pulls;
pub mod read;
pub mod recent;
pub mod sample;
pub mod tree;
