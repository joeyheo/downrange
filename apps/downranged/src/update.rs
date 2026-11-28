//! Updating Downrange from inside Downrange.
//!
//! Nothing here runs unless a person asks for it. There is no background check, no schedule,
//! and nothing is sent except the request for the release list and the files themselves.
//!
//! How it gets files: it runs the operating system's `curl`. Downrange still has no HTTP or TLS
//! code of its own, and every other program in it still cannot reach a network.
//!
//! What is checked before anything is replaced:
//! - the archive's SHA-256 matches the checksum file published with the release;
//! - the new `downranged` runs and reports the version the release claims.
//!
//! What is not checked: who made the release. The checksum comes from the same place as the
//! archive, so it catches a damaged download, not a forged release. Signed releases are the
//! fix and are not done yet. The old programs are kept, and `rollback` puts them back.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Where the release list comes from unless `--source` says otherwise.
pub const DEFAULT_SOURCE: &str = "https://api.github.com/repos/joeyheo/downrange/releases?per_page=20";
const PREVIOUS: &str = ".downrange-previous";

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
    0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
    0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// SHA-256 (FIPS 180-4). Written out here so the updater needs no new dependency.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend(((data.len() as u64) * 8).to_be_bytes());
    for block in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for (a, b) in h.iter_mut().zip(v) {
            *a = a.wrapping_add(b);
        }
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A version such as "0.2.0-alpha.1". A version with nothing after the numbers is newer than
/// the same numbers with "-alpha.1" after them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    nums: [u64; 3],
    pre: Vec<String>,
}

impl Version {
    pub fn parse(text: &str) -> Option<Version> {
        let t = text.trim().trim_start_matches('v');
        let (main, pre) = t.split_once('-').map_or((t, ""), |(a, b)| (a, b));
        let mut nums = [0u64; 3];
        let mut parts = main.split('.');
        for n in nums.iter_mut() {
            *n = parts.next()?.parse().ok()?;
        }
        if parts.next().is_some() {
            return None;
        }
        Some(Version {
            nums,
            pre: if pre.is_empty() {
                Vec::new()
            } else {
                pre.split('.').map(String::from).collect()
            },
        })
    }

    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.nums
            .cmp(&other.nums)
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (a, b) in self.pre.iter().zip(&other.pre) {
                        let ord = match (a.parse::<u64>(), b.parse::<u64>()) {
                            (Ok(x), Ok(y)) => x.cmp(&y),
                            (Ok(_), Err(_)) => Ordering::Less,
                            (Err(_), Ok(_)) => Ordering::Greater,
                            (Err(_), Err(_)) => a.cmp(b),
                        };
                        if ord != Ordering::Equal {
                            return ord;
                        }
                    }
                    self.pre.len().cmp(&other.pre.len())
                }
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The name releases use for this computer, or None if no archive is built for it.
pub fn platform() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some("macos-arm64"),
        ("macos", "x86_64") => Some("macos-x86_64"),
        ("linux", "x86_64") => Some("linux-x86_64"),
        ("windows", "x86_64") => Some("windows-x86_64"),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Candidate {
    pub tag: String,
    pub version: String,
    pub prerelease: bool,
    pub archive_name: String,
    pub archive_url: String,
    pub sums_url: String,
    /// The release's own description, cut to a few lines.
    pub notes: String,
}

/// The newest release that is newer than `current` and has an archive and a checksum file for
/// `platform`. Pre-releases count only if `allow_pre`. Drafts never count.
pub fn pick(releases_json: &str, current: &str, platform: &str, allow_pre: bool) -> Result<Option<Candidate>, String> {
    let now = Version::parse(current).ok_or(format!("this build's version '{current}' can't be read"))?;
    let list: serde_json::Value = serde_json::from_str(releases_json).map_err(|e| format!("the release list is not JSON ({e})"))?;
    let Some(list) = list.as_array() else {
        let why = list.get("message").and_then(|m| m.as_str()).unwrap_or("it is not a list");
        return Err(format!("the release list can't be used: {why}"));
    };
    let mut best: Option<(Version, Candidate)> = None;
    for r in list {
        let tag = r["tag_name"].as_str().unwrap_or("");
        let Some(v) = Version::parse(tag) else { continue };
        if r["draft"].as_bool().unwrap_or(false) || v <= now || (v.is_prerelease() && !allow_pre) {
            continue;
        }
        let assets = r["assets"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let url = |name: &str| {
            assets
                .iter()
                .find(|a| a["name"].as_str() == Some(name))
                .and_then(|a| a["browser_download_url"].as_str())
                .map(String::from)
        };
        let ext = if platform.starts_with("windows") { "zip" } else { "tar.gz" };
        let archive_name = format!("downrange-{tag}-{platform}.{ext}");
        let (Some(archive_url), Some(sums_url)) = (url(&archive_name), url(&format!("SHA256SUMS-{platform}.txt"))) else {
            continue;
        };
        if best.as_ref().is_none_or(|(b, _)| v > *b) {
            let notes: String = r["body"].as_str().unwrap_or("").lines().take(12).collect::<Vec<_>>().join("\n");
            let c = Candidate {
                tag: tag.into(),
                version: tag.trim_start_matches('v').into(),
                prerelease: v.is_prerelease(),
                archive_name,
                archive_url,
                sums_url,
                notes,
            };
            best = Some((v, c));
        }
    }
    Ok(best.map(|b| b.1))
}

/// Fetch one address into a file with the system's curl. Only https, and file: for a mirror on
/// disk or a test. Redirects may only go to https.
fn fetch(url: &str, out: &Path) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("file://")) {
        return Err(format!("refusing {url}: only https and file addresses are fetched"));
    }
    let agent = format!("downrange-update/{}", downrange_core::version::APP);
    let result = Command::new("curl")
        .args([
            "-fsSL",
            "--proto",
            "=https,file",
            "--proto-redir",
            "=https",
            "--max-time",
            "900",
            "--retry",
            "2",
            "-A",
            &agent,
            "-o",
        ])
        .arg(out)
        .arg(url)
        .output();
    match result {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => {
            let why = String::from_utf8_lossy(&o.stderr).trim().to_string();
            let hint = if why.contains("404") {
                " The repository may be private, or the release may have been removed."
            } else {
                ""
            };
            Err(format!(
                "could not fetch {url}: {}.{hint}",
                if why.is_empty() { format!("curl exited with {}", o.status) } else { why }
            ))
        }
        Err(e) => Err(format!(
            "could not run curl ({e}). The updater needs the `curl` program that comes with macOS, Windows 10 and most Linux systems."
        )),
    }
}

/// Ask the source what the newest usable release is.
pub fn check(source: &str, current: &str, platform: &str, allow_pre: bool, work: &Path) -> Result<Option<Candidate>, String> {
    std::fs::create_dir_all(work).map_err(|e| format!("cannot create {}: {e}", work.display()))?;
    let list = work.join("releases.json");
    fetch(source, &list)?;
    let text = std::fs::read_to_string(&list).map_err(|e| format!("cannot read the release list: {e}"))?;
    pick(&text, current, platform, allow_pre)
}

/// Download the archive and its checksum file, and refuse the archive if they disagree.
pub fn download(c: &Candidate, work: &Path) -> Result<PathBuf, String> {
    let (archive, sums) = (work.join(&c.archive_name), work.join("SHA256SUMS.txt"));
    fetch(&c.sums_url, &sums)?;
    fetch(&c.archive_url, &archive)?;
    let listed = std::fs::read_to_string(&sums).map_err(|e| format!("cannot read the checksum file: {e}"))?;
    let want = listed
        .lines()
        .filter_map(|l| l.split_once(char::is_whitespace))
        .find(|(_, name)| name.trim().trim_start_matches('*') == c.archive_name)
        .map(|(h, _)| h.trim().to_ascii_lowercase())
        .ok_or(format!("the checksum file does not list {}", c.archive_name))?;
    let bytes = std::fs::read(&archive).map_err(|e| format!("cannot read the download: {e}"))?;
    let got = hex(&sha256(&bytes));
    if got != want {
        let _ = std::fs::remove_file(&archive);
        return Err(format!(
            "checksum mismatch for {}: the release says {want}, the download is {got}. Nothing was changed.",
            c.archive_name
        ));
    }
    Ok(archive)
}

fn programs(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    out.sort();
    out
}

/// Unpack a verified archive, check the new daemon runs and is the version promised, then
/// replace the programs in `install_dir`. The old ones go to a folder beside them.
pub fn install(archive: &Path, c: &Candidate, install_dir: &Path, work: &Path) -> Result<Vec<String>, String> {
    let staging = work.join("unpacked");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| format!("cannot create {}: {e}", staging.display()))?;
    let status = Command::new("tar")
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(&staging)
        .status()
        .map_err(|e| format!("could not run tar ({e})"))?;
    if !status.success() {
        return Err(format!("tar could not unpack {}", archive.display()));
    }
    let new_bin = std::fs::read_dir(&staging)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("bin"))
        .find(|p| p.is_dir())
        .ok_or("the archive has no bin folder; it is not a Downrange release")?;
    let exe = if cfg!(windows) { ".exe" } else { "" };
    let probe = Command::new(new_bin.join(format!("downranged{exe}")))
        .arg("--version")
        .output()
        .map_err(|e| format!("the new downranged does not start on this computer ({e}). Nothing was changed."))?;
    let said = String::from_utf8_lossy(&probe.stdout);
    if !probe.status.success() || !said.contains(&c.version) {
        return Err(format!(
            "the new downranged reports '{}', not version {}. Nothing was changed.",
            said.trim(),
            c.version
        ));
    }
    let previous = install_dir.join(PREVIOUS);
    let _ = std::fs::remove_dir_all(&previous);
    std::fs::create_dir_all(&previous).map_err(|e| format!("cannot create {}: {e}. Is {} writable?", previous.display(), install_dir.display()))?;
    let fail = |what: &str, p: &Path, e: std::io::Error| {
        format!(
            "cannot {what} {}: {e}. Run `downrange-update rollback` to put back anything already moved.",
            p.display()
        )
    };
    let mut replaced = Vec::new();
    for new in programs(&new_bin) {
        let name = new.file_name().unwrap().to_string_lossy().into_owned();
        let target = install_dir.join(&name);
        if target.exists() {
            // A program that is running can be renamed, on every platform, but not written over.
            std::fs::rename(&target, previous.join(&name)).map_err(|e| fail("move aside", &target, e))?;
        }
        std::fs::copy(&new, &target).map_err(|e| fail("write", &target, e))?;
        replaced.push(name);
    }
    std::fs::write(previous.join("VERSION"), downrange_core::version::APP).map_err(|e| fail("write", &previous, e))?;
    Ok(replaced)
}

/// Put back the programs the last update replaced. Returns their names and the version they are.
pub fn rollback(install_dir: &Path) -> Result<(Vec<String>, String), String> {
    let previous = install_dir.join(PREVIOUS);
    let version =
        std::fs::read_to_string(previous.join("VERSION")).map_err(|_| format!("there is no earlier version kept in {}", install_dir.display()))?;
    let mut restored = Vec::new();
    for old in programs(&previous) {
        let name = old.file_name().unwrap().to_string_lossy().into_owned();
        if name == "VERSION" {
            continue;
        }
        let target = install_dir.join(&name);
        if target.exists() {
            let aside = install_dir.join(format!("{name}.replaced"));
            let _ = std::fs::remove_file(&aside);
            std::fs::rename(&target, &aside).map_err(|e| format!("cannot move {} aside: {e}", target.display()))?;
            // Best effort: on Windows a running program can't be deleted, and that is fine.
            let _ = std::fs::remove_file(&aside);
        }
        std::fs::rename(&old, &target).map_err(|e| format!("cannot restore {}: {e}", target.display()))?;
        restored.push(name);
    }
    let _ = std::fs::remove_dir_all(&previous);
    Ok((restored, version.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_the_published_test_vectors() {
        assert_eq!(hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            hex(&sha256(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            hex(&sha256(&vec![b'a'; 1_000_000])),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn versions_order_the_way_releases_do() {
        let v = |s: &str| Version::parse(s).unwrap();
        assert!(v("0.2.0-alpha.1") > v("0.1.0"));
        assert!(v("0.2.0") > v("0.2.0-alpha.1"));
        assert!(v("0.2.0-alpha.2") > v("0.2.0-alpha.1"));
        assert!(v("0.2.0-alpha.10") > v("0.2.0-alpha.9"));
        assert!(v("0.2.0-beta.1") > v("0.2.0-alpha.9"));
        assert!(v("v1.0.0") > v("0.99.99"));
        assert_eq!(v("v0.2.0-alpha.1"), v("0.2.0-alpha.1"));
        assert!(Version::parse("latest").is_none() && Version::parse("1.2").is_none() && Version::parse("1.2.3.4").is_none());
    }

    fn release(tag: &str, pre: bool, draft: bool, platforms: &[&str]) -> serde_json::Value {
        let mut assets = Vec::new();
        for p in platforms {
            let ext = if p.starts_with("windows") { "zip" } else { "tar.gz" };
            for name in [format!("downrange-{tag}-{p}.{ext}"), format!("SHA256SUMS-{p}.txt")] {
                assets.push(serde_json::json!({ "name": name, "browser_download_url": format!("https://example.invalid/{tag}/{name}") }));
            }
        }
        serde_json::json!({ "tag_name": tag, "prerelease": pre, "draft": draft, "body": "notes", "assets": assets })
    }

    #[test]
    fn the_newest_usable_release_is_picked() {
        let list = serde_json::json!([
            release("v0.3.0-alpha.1", true, false, &["linux-x86_64", "macos-arm64"]),
            release("v0.2.1", false, false, &["linux-x86_64", "windows-x86_64"]),
            release("v0.9.0", false, true, &["linux-x86_64"]),
            release("v0.4.0", false, false, &["macos-arm64"]),
            release("not-a-version", false, false, &["linux-x86_64"]),
            release("v0.1.0", false, false, &["linux-x86_64"]),
        ])
        .to_string();
        let pick = |cur: &str, plat: &str, pre: bool| pick(&list, cur, plat, pre).unwrap().map(|c| c.tag);
        assert_eq!(pick("0.2.0-alpha.1", "linux-x86_64", true).as_deref(), Some("v0.3.0-alpha.1"));
        assert_eq!(pick("0.2.0-alpha.1", "linux-x86_64", false).as_deref(), Some("v0.2.1"));
        // A draft never counts, and a release with no archive for this platform is skipped.
        assert_eq!(pick("0.2.0", "macos-arm64", false).as_deref(), Some("v0.4.0"));
        assert_eq!(pick("0.2.0", "windows-x86_64", true).as_deref(), Some("v0.2.1"));
        assert_eq!(pick("0.4.0", "macos-arm64", true), None);
        assert_eq!(
            pick("0.3.0-alpha.1", "linux-x86_64", true),
            None,
            "never offers the version already running, or an older one"
        );
        let c = super::pick(&list, "0.1.0", "windows-x86_64", false).unwrap().unwrap();
        assert!(c.archive_name.ends_with(".zip") && c.sums_url.ends_with("SHA256SUMS-windows-x86_64.txt"));
        // What GitHub answers for a private or missing repository.
        assert!(super::pick(r#"{"message":"Not Found"}"#, "0.1.0", "linux-x86_64", true)
            .unwrap_err()
            .contains("Not Found"));
        assert!(super::pick("<html>", "0.1.0", "linux-x86_64", true).is_err());
    }

    #[test]
    fn only_https_and_file_addresses_are_fetched() {
        let out = std::env::temp_dir().join("downrange-update-never");
        assert!(fetch("http://example.invalid/x", &out).unwrap_err().contains("only https and file"));
        assert!(fetch("ftp://example.invalid/x", &out).is_err());
        assert!(!out.exists());
    }
}
