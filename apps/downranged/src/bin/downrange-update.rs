//! downrange-update: look for a newer Downrange, install it, or go back. Only when asked.

use std::io::Write;
use std::path::PathBuf;

use downranged::update;

const USAGE: &str = "\
downrange-update: update Downrange in place

  downrange-update check     [--source <url>] [--stable] [--json]
  downrange-update install   [--source <url>] [--stable] [--yes] [--dir <folder>]
  downrange-update rollback  [--dir <folder>]

check     ask whether a newer release exists for this computer. Changes nothing.
install   download it, verify its checksum, check it runs, then replace the programs in the
          folder this program is in. The old ones are kept beside them.
rollback  put the old programs back.

--stable  ignore pre-releases. By default a pre-release build is offered newer pre-releases.
--source  where the release list is. https or file addresses only.
--yes     don't ask before replacing anything.

This is the only Downrange program that touches a network, it only does so when you run it, and
it sends nothing but the requests for the list and the files. Stop any running Downrange first.
The checksum guards against a damaged download. It does not prove who published the release.
";

fn value(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

fn real_main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    if has("--version") || has("-V") {
        println!("{}", downrange_core::version::banner("downrange-update"));
        return Ok(());
    }
    let current = downrange_core::version::APP;
    let dir = match value(&args, "--dir") {
        Some(d) => PathBuf::from(d),
        None => std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(PathBuf::from))
            .ok_or("cannot tell which folder this program is in; give --dir")?,
    };
    let command = args.first().map(String::as_str);
    if command == Some("rollback") {
        let (names, version) = update::rollback(&dir)?;
        println!("Put back {} programs in {}. They are version {version}.", names.len(), dir.display());
        return Ok(());
    }
    if !matches!(command, Some("check") | Some("install")) {
        print!("{USAGE}");
        return Ok(());
    }
    let platform = update::platform().ok_or(format!(
        "no release archive is built for this computer ({} {}). Build from source to update.",
        std::env::consts::OS,
        std::env::consts::ARCH
    ))?;
    let source = value(&args, "--source").unwrap_or_else(|| update::DEFAULT_SOURCE.into());
    let allow_pre = !has("--stable") && update::Version::parse(current).is_some_and(|v| v.is_prerelease());
    let work = std::env::temp_dir().join(format!("downrange-update-{}", std::process::id()));
    let found = update::check(&source, current, platform, allow_pre, &work);
    let result = (|| {
        let found = found?;
        if has("--json") {
            println!("{}", serde_json::json!({ "current": current, "platform": platform, "available": found }));
            return Ok(());
        }
        let Some(c) = found else {
            println!("Downrange {current} is the newest release for {platform}.");
            return Ok(());
        };
        println!(
            "Downrange {} is available. You have {current}.{}",
            c.version,
            if c.prerelease { " It is a pre-release." } else { "" }
        );
        if !c.notes.trim().is_empty() {
            println!("\n{}\n", c.notes.trim());
        }
        if command == Some("check") {
            println!("Install it with: downrange-update install");
            return Ok(());
        }
        if !has("--yes") {
            print!(
                "Replace the programs in {} with {}? Stop any running Downrange first. Type yes: ",
                dir.display(),
                c.version
            );
            let _ = std::io::stdout().flush();
            let mut answer = String::new();
            let _ = std::io::stdin().read_line(&mut answer);
            if answer.trim() != "yes" {
                println!("Nothing was changed.");
                return Ok(());
            }
        }
        println!("Downloading {} ...", c.archive_name);
        let archive = update::download(&c, &work)?;
        println!("Checksum matches. Installing ...");
        let replaced = update::install(&archive, &c, &dir, &work)?;
        println!(
            "Replaced {} programs in {}. Downrange is now {}.",
            replaced.len(),
            dir.display(),
            c.version
        );
        println!("The old ones are kept. To go back: downrange-update rollback");
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
}

fn main() {
    if let Err(e) = real_main() {
        eprintln!("downrange-update: {e}");
        std::process::exit(2);
    }
}
