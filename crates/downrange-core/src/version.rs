//! Every version number Downrange writes into a file or sends over a socket lives here.
//!
//! Policy before 1.0: each of these is a single integer. A reader accepts its own number and
//! any older one it still knows how to read. It refuses a newer one with a message that says
//! which side to upgrade. Nothing is guessed. See `docs/09-versioning.md`.

/// Version of the workspace this binary was built from.
pub const APP: &str = env!("CARGO_PKG_VERSION");

/// Client stream protocol (`ipc.rs`). The daemon and the workstation must match exactly.
pub const STREAM_PROTOCOL: u32 = crate::ipc::PROTOCOL;

/// Mission file format, the `downrange_schema` key. This is also the configuration format:
/// Downrange has no other configuration file.
pub const MISSION_SCHEMA: u32 = 2;

/// Recording layout: MCAP profile "downrange", one raw-frame topic, mission TOML in metadata.
pub const RECORDING_FORMAT: u32 = 1;

/// One line for `--version`.
pub fn banner(binary: &str) -> String {
    format!("{binary} {APP} (stream protocol {STREAM_PROTOCOL}, mission schema {MISSION_SCHEMA}, recording format {RECORDING_FORMAT})")
}

/// Check a version number read from a file against what this build supports.
/// `what` names the thing for the error message, e.g. "mission schema".
pub fn check(what: &str, found: u32, supported: u32) -> Result<(), String> {
    if found == 0 {
        return Err(format!("{what} version 0 is not valid; versions start at 1"));
    }
    if found > supported {
        return Err(format!(
            "{what} version {found} is newer than this build of Downrange {APP} understands (up to {supported}). Upgrade Downrange to read it"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_versions_are_refused_with_a_message_that_says_what_to_do() {
        assert!(check("mission schema", 1, 1).is_ok());
        let e = check("mission schema", 2, 1).unwrap_err();
        assert!(e.contains("newer") && e.contains("Upgrade Downrange"), "{e}");
        assert!(check("recording format", 0, 1).is_err());
    }

    #[test]
    fn the_banner_names_every_format_version() {
        let b = banner("downranged");
        assert!(b.starts_with("downranged ") && b.contains("stream protocol") && b.contains("mission schema") && b.contains("recording format"));
    }
}
