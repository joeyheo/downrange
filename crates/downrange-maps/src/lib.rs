//! Map imagery for Downrange, with no network: tile maths, PMTiles packs and tile folders.
//!
//! The console reads imagery through this crate. Only the separate `downrange-tiles` program
//! downloads anything, and it writes packs with this crate too.

pub mod pmtiles;
pub mod source;
pub mod tile;

pub use pmtiles::{About, Pack};
pub use source::Imagery;
pub use tile::{Bounds, Tile};
