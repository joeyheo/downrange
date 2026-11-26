//! What the desktop shortcut runs: `downrange` with no arguments, which shows the start screen.
//!
//! On Windows this is built as a window program, so double-clicking it doesn't leave a console
//! window open behind the app. The programs it starts share its hidden console. Everywhere
//! else it simply runs `downrange`. Use `downrange` itself from a terminal.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::Command;

fn main() {
    let Ok(exe) = std::env::current_exe() else { std::process::exit(2) };
    // Next to this program, or in the `bin` folder beside it, which is where release
    // archives put the programs. This one sits at the top so it's the obvious thing to open.
    let name = format!("downrange{}", std::env::consts::EXE_SUFFIX);
    let here = exe.with_file_name(&name);
    let launcher = if here.is_file() { here } else { exe.with_file_name("bin").join(&name) };
    let mut cmd = Command::new(launcher);
    cmd.args(std::env::args_os().skip(1));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: a console the children can share, never shown.
        cmd.creation_flags(0x0800_0000);
    }
    let code = cmd.status().ok().and_then(|s| s.code()).unwrap_or(2);
    std::process::exit(code);
}
