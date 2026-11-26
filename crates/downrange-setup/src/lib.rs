//! First-run setup. Reads a CSV a user already has and proposes a mission file and dashboard
//! pages for it, and turns lines of text into frames the daemon accepts.
//!
//! Everything here is rules. The same file gives the same proposal every time, and every guess
//! carries the reason it was made. Nothing here talks to a network or a model.
pub mod csv;
pub mod emit;
pub mod feed;
pub mod infer;
pub mod project;
pub mod template;
pub mod workspace;
