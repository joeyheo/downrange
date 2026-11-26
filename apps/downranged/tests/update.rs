//! The updater end to end against a release kept on disk: find it, verify it, install it,
//! refuse a bad one, and go back. No network. Unix only: the stand-in programs are shell scripts.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use downranged::update;

fn script(path: &Path, says: &str) {
    std::fs::write(path, format!("#!/bin/sh\necho \"{says}\"\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A fake release folder: an archive, its checksum file and a release list pointing at them.
fn publish(root: &Path, tag: &str, reports: &str, corrupt_sum: bool) -> String {
    let platform = "test-plat";
    let name = format!("downrange-{tag}-{platform}");
    let bin = root.join(&name).join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    script(&bin.join("downranged"), &format!("downranged {reports}"));
    script(&bin.join("downrange"), &format!("downrange {reports}"));
    script(&bin.join("downrange-new-tool"), "new");
    let archive = root.join(format!("{name}.tar.gz"));
    assert!(Command::new("tar")
        .arg("czf")
        .arg(&archive)
        .arg("-C")
        .arg(root)
        .arg(&name)
        .status()
        .unwrap()
        .success());
    let mut sum = update::hex(&update::sha256(&std::fs::read(&archive).unwrap()));
    if corrupt_sum {
        sum.replace_range(0..1, if sum.starts_with('0') { "1" } else { "0" });
    }
    let sums = root.join(format!("SHA256SUMS-{platform}.txt"));
    std::fs::write(&sums, format!("{sum}  {name}.tar.gz\n")).unwrap();
    let url = |p: &Path| format!("file://{}", p.display());
    let list = serde_json::json!([{ "tag_name": tag, "prerelease": false, "draft": false, "body": "What changed.",
        "assets": [{ "name": format!("{name}.tar.gz"), "browser_download_url": url(&archive) }, { "name": format!("SHA256SUMS-{platform}.txt"), "browser_download_url": url(&sums) }] }]);
    let list_path = root.join("releases.json");
    std::fs::write(&list_path, list.to_string()).unwrap();
    url(&list_path)
}

fn fresh(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("downrange-upd-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn says(p: &Path) -> String {
    String::from_utf8_lossy(&Command::new(p).output().unwrap().stdout).trim().to_string()
}

#[test]
fn find_verify_install_and_roll_back() {
    let root = fresh("ok");
    let (server, install, work) = (root.join("server"), root.join("install"), root.join("work"));
    std::fs::create_dir_all(&install).unwrap();
    script(&install.join("downranged"), "downranged old");
    script(&install.join("downrange"), "downrange old");
    std::fs::write(install.join("my-notes.txt"), "mine").unwrap();
    let source = publish(&server, "v99.0.0", "99.0.0", false);

    // Nothing newer than a later version; something newer than this build.
    assert_eq!(update::check(&source, "99.0.0", "test-plat", true, &work).unwrap(), None);
    let c = update::check(&source, "0.2.0-alpha.1", "test-plat", false, &work)
        .unwrap()
        .expect("a newer release");
    assert_eq!((c.version.as_str(), c.notes.as_str()), ("99.0.0", "What changed."));

    let archive = update::download(&c, &work).unwrap();
    let mut replaced = update::install(&archive, &c, &install, &work).unwrap();
    replaced.sort();
    assert_eq!(replaced, ["downrange", "downrange-new-tool", "downranged"]);
    assert_eq!(says(&install.join("downranged")), "downranged 99.0.0");
    assert_eq!(
        std::fs::read_to_string(install.join("my-notes.txt")).unwrap(),
        "mine",
        "files that aren't ours are left alone"
    );
    assert_eq!(says(&install.join(".downrange-previous/downranged")), "downranged old");

    let (restored, _) = update::rollback(&install).unwrap();
    assert_eq!(restored.len(), 2);
    assert_eq!(says(&install.join("downranged")), "downranged old");
    assert_eq!(says(&install.join("downrange")), "downrange old");
    assert!(update::rollback(&install).unwrap_err().contains("no earlier version"));
}

#[test]
fn a_bad_checksum_or_a_lying_release_changes_nothing() {
    let root = fresh("bad");
    let (install, work) = (root.join("install"), root.join("work"));
    std::fs::create_dir_all(&install).unwrap();
    script(&install.join("downranged"), "downranged old");

    // The checksum file disagrees with the archive.
    let source = publish(&root.join("s1"), "v99.0.0", "99.0.0", true);
    let c = update::check(&source, "0.1.0", "test-plat", true, &work).unwrap().unwrap();
    let err = update::download(&c, &work).unwrap_err();
    assert!(err.contains("checksum mismatch") && err.contains("Nothing was changed"), "{err}");
    assert!(!work.join(&c.archive_name).exists(), "the bad download is deleted");

    // The archive is intact but the program inside is not the version the release claims.
    let source = publish(&root.join("s2"), "v99.0.0", "1.2.3", false);
    let c = update::check(&source, "0.1.0", "test-plat", true, &work).unwrap().unwrap();
    let archive = update::download(&c, &work).unwrap();
    let err = update::install(&archive, &c, &install, &work).unwrap_err();
    assert!(err.contains("not version 99.0.0"), "{err}");
    assert_eq!(says(&install.join("downranged")), "downranged old");
    assert!(!install.join(".downrange-previous").exists());

    // A source that isn't there says so.
    let err = update::check("file:///nonexistent/downrange/releases.json", "0.1.0", "test-plat", true, &work).unwrap_err();
    assert!(err.contains("could not fetch"), "{err}");
}
