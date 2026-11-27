//! Files a workspace's widgets read and write by name, such as the system diagram's
//! `system.toml`. On a computer they are files beside the layout. In a browser tab there is
//! no folder: the workspace's files are held here, by name, and a change is kept with the
//! workspace in the browser's storage.

use std::io;
#[cfg(target_arch = "wasm32")]
use std::sync::Mutex;

#[cfg(target_arch = "wasm32")]
static FILES: Mutex<Vec<(String, String, bool)>> = Mutex::new(Vec::new());

/// The name a path is held under in a tab: its last part.
#[cfg(target_arch = "wasm32")]
fn name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// In a tab: the files of the workspace now open. Replaces what was there.
#[cfg(target_arch = "wasm32")]
pub fn set_workspace(files: Vec<(String, String)>) {
    *FILES.lock().unwrap() = files.into_iter().map(|(n, t)| (n, t, false)).collect();
}

/// In a tab: files written since the last call, by name.
#[cfg(target_arch = "wasm32")]
pub fn take_changed() -> Vec<(String, String)> {
    let mut f = FILES.lock().unwrap();
    f.iter_mut()
        .filter(|e| e.2)
        .map(|e| {
            e.2 = false;
            (e.0.clone(), e.1.clone())
        })
        .collect()
}

pub fn read_to_string(path: &str) -> io::Result<String> {
    #[cfg(target_arch = "wasm32")]
    {
        let f = FILES.lock().unwrap();
        f.iter()
            .find(|e| e.0 == name(path))
            .map(|e| e.1.clone())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "this workspace in the browser has no file by that name"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    std::fs::read_to_string(path)
}

pub fn write(path: &str, text: &str) -> io::Result<()> {
    #[cfg(target_arch = "wasm32")]
    {
        let mut f = FILES.lock().unwrap();
        let n = name(path).to_string();
        match f.iter_mut().find(|e| e.0 == n) {
            Some(e) => {
                e.1 = text.into();
                e.2 = true;
            }
            None => f.push((n, text.into(), true)),
        }
        Ok(())
    }
    #[cfg(not(target_arch = "wasm32"))]
    std::fs::write(path, text)
}
