//! downrange-tiles: download map imagery for an area into one PMTiles pack that Downrange reads
//! with no network. This is the only Downrange program that uses the network, and only while
//! you run it. The console starts it for you from Map imagery... when you ask it to.
//!
//!   downrange-tiles fetch --source usgs --around 38.5758,-121.7331 --radius-km 1 --zoom 12-16 --out site.pmtiles
//!   downrange-tiles fetch --source usgs --along route.csv --buffer-m 1500 --zoom 6-11 --out route.pmtiles
//!   downrange-tiles fetch --source "https://tiles.example.org/{z}/{x}/{y}.jpg" --credit "Imagery: Example" ...
//!   downrange-tiles pack <tile folder> <out.pmtiles>
//!   downrange-tiles info <pack or folder>
//!   downrange-tiles sources

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use downrange_maps::pmtiles::{self, About};
use downrange_maps::tile::{self, Bounds, Tile};
use downrange_maps::Imagery;

/// Built-in sources: free to download, keep and share, with the credit they ask for.
struct Source {
    id: &'static str,
    url: &'static str,
    name: &'static str,
    credit: &'static str,
    licence: &'static str,
    max_zoom: u8,
    covers: &'static str,
}

const SOURCES: &[Source] = &[
    Source {
        id: "usgs",
        url: "https://basemap.nationalmap.gov/arcgis/rest/services/USGSImageryOnly/MapServer/tile/{z}/{y}/{x}",
        name: "USGS The National Map: Orthoimagery",
        credit: "Imagery: USGS The National Map",
        licence: "Public domain (US Government work)",
        max_zoom: 16,
        covers: "the United States, about 1 m per pixel at zoom 16",
    },
    Source {
        id: "s2cloudless",
        url: "https://tiles.maps.eox.at/wmts/1.0.0/s2cloudless_3857/default/g/{z}/{y}/{x}.jpg",
        name: "Sentinel-2 cloudless 2016 by EOX IT Services GmbH",
        credit: "Sentinel-2 cloudless 2016 by EOX (contains modified Copernicus Sentinel data 2016)",
        licence: "CC BY 4.0",
        max_zoom: 14,
        covers: "the whole world, about 10 m per pixel",
    },
];

/// Hosts whose terms forbid bulk downloading. OpenStreetMap's tile servers are for viewing a
/// map in a browser, not for offline copies: operations.osmfoundation.org/policies/tiles
const REFUSED_HOSTS: &[&str] = &["tile.openstreetmap.org", "openstreetmap.org/"];

/// More tiles than this needs --many, so a typo in the area can't start a day-long download.
const MANY: usize = 20_000;
/// A rough size for one satellite tile, for estimates before anything is downloaded.
const TYPICAL_TILE_BYTES: usize = 20_000;

fn usage() -> ! {
    eprintln!(
        "downrange-tiles: download map imagery into a pack Downrange reads offline.

  downrange-tiles fetch --source SOURCE AREA --zoom Z0-Z1 --out FILE.pmtiles [--name NAME]
                        [--credit TEXT] [--licence TEXT] [--estimate] [--progress] [--many]
                        [--folder DIR]  (write z/x/y files there instead of a pack)
      SOURCE  usgs, s2cloudless, or a URL with {{z}}, {{x}} and {{y}} (or {{-y}} for TMS)
      AREA    --around LAT,LON --radius-km R     a square round a point
              --box WEST,SOUTH,EAST,NORTH        a box in degrees
              --along FILE.csv --buffer-m M      a corridor round a route (lat,lon lines)
  downrange-tiles pack FOLDER OUT.pmtiles [--name NAME]   pack a z/x/y tile folder
  downrange-tiles info FILE.pmtiles|FOLDER
  downrange-tiles sources

Nothing else in Downrange uses the network."
    );
    std::process::exit(2)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("fetch") => fetch(&args[1..]),
        Some("pack") => pack(&args[1..]),
        Some("info") => info(&args[1..]),
        Some("sources") => {
            for s in SOURCES {
                println!(
                    "{:12} {} ({}). {}, max zoom {}. Credit: {}",
                    s.id, s.name, s.licence, s.covers, s.max_zoom, s.credit
                );
            }
            Ok(())
        }
        _ => usage(),
    };
    if let Err(e) = result {
        eprintln!("downrange-tiles: {e}");
        std::process::exit(1);
    }
}

/// The value after `--flag`.
fn opt<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn numbers(s: &str, n: usize, what: &str) -> Result<Vec<f64>, String> {
    let v: Vec<f64> = s
        .split(',')
        .map(|x| x.trim().parse::<f64>())
        .collect::<Result<_, _>>()
        .map_err(|_| format!("{what}: {s:?} is not {n} numbers"))?;
    if v.len() != n {
        return Err(format!("{what}: {s:?} is not {n} numbers"));
    }
    Ok(v)
}

fn zooms(s: &str) -> Result<(u8, u8), String> {
    let (a, b) = s.split_once('-').unwrap_or((s, s));
    let (a, b): (u8, u8) = (
        a.trim().parse().map_err(|_| format!("--zoom {s:?}"))?,
        b.trim().parse().map_err(|_| format!("--zoom {s:?}"))?,
    );
    if a > b || b > 22 {
        return Err(format!("--zoom {s:?}: lowest first, at most 22"));
    }
    Ok((a, b))
}

/// `lat,lon` lines, `#` comments: the same format as Downrange's course files.
fn read_route(path: &Path) -> Result<Vec<(f64, f64)>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let pts: Vec<(f64, f64)> = text
        .lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .filter_map(|l| {
            let (a, b) = l.split_once(',')?;
            Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
        })
        .collect();
    if pts.len() < 2 {
        return Err(format!("{}: needs at least two lat,lon lines", path.display()));
    }
    Ok(pts)
}

fn fetch(args: &[String]) -> Result<(), String> {
    let source = opt(args, "--source").ok_or("--source is needed (usgs, s2cloudless or a URL)")?;
    let builtin = SOURCES.iter().find(|s| s.id == source);
    let (url, mut about, max_zoom) = match builtin {
        Some(s) => (
            s.url.to_string(),
            About {
                attribution: s.credit.into(),
                licence: s.licence.into(),
                source: s.url.into(),
                ..Default::default()
            },
            s.max_zoom,
        ),
        None => {
            if !(source.starts_with("https://") || source.starts_with("http://"))
                || !source.contains("{z}")
                || !source.contains("{x}")
                || !(source.contains("{y}") || source.contains("{-y}"))
            {
                return Err(format!(
                    "--source {source:?}: not usgs or s2cloudless, and not a URL with {{z}}, {{x}} and {{y}}"
                ));
            }
            if REFUSED_HOSTS.iter().any(|h| source.contains(h)) {
                return Err("OpenStreetMap's tile servers don't allow downloading areas for offline use (operations.osmfoundation.org/policies/tiles). Use a provider whose terms allow it, or your own tile server.".into());
            }
            let credit = opt(args, "--credit").ok_or("a URL source needs --credit: the credit its terms ask you to show")?;
            (
                source.to_string(),
                About {
                    attribution: credit.into(),
                    licence: opt(args, "--licence").unwrap_or("").into(),
                    source: source.into(),
                    ..Default::default()
                },
                22,
            )
        }
    };
    let out = PathBuf::from(
        opt(args, "--out")
            .or(opt(args, "--folder"))
            .ok_or("--out FILE.pmtiles (or --folder DIR) is needed")?,
    );
    about.name = opt(args, "--name")
        .map(str::to_string)
        .unwrap_or_else(|| out.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    let (z0, z1) = zooms(opt(args, "--zoom").ok_or("--zoom Z0-Z1 is needed, e.g. 12-16")?)?;
    let z1 = z1.min(max_zoom);
    if z0 > z1 {
        return Err(format!("this source goes no further than zoom {max_zoom}"));
    }
    let tiles = if let Some(c) = opt(args, "--around") {
        let v = numbers(c, 2, "--around")?;
        let r: f64 = opt(args, "--radius-km")
            .ok_or("--around needs --radius-km")?
            .parse()
            .map_err(|_| "--radius-km: a number")?;
        about.description = format!("{r} km round {:.5}, {:.5}", v[0], v[1]);
        tile::tiles_in(&Bounds::around(v[0], v[1], r), z0, z1)
    } else if let Some(b) = opt(args, "--box") {
        let v = numbers(b, 4, "--box")?;
        about.description = format!("box {:.4}, {:.4} to {:.4}, {:.4}", v[0], v[1], v[2], v[3]);
        tile::tiles_in(
            &Bounds {
                west: v[0],
                south: v[1],
                east: v[2],
                north: v[3],
            },
            z0,
            z1,
        )
    } else if let Some(f) = opt(args, "--along") {
        let route = read_route(Path::new(f))?;
        let m: f64 = opt(args, "--buffer-m").unwrap_or("1000").parse().map_err(|_| "--buffer-m: a number")?;
        about.description = format!("{m:.0} m either side of the route in {f}");
        tile::tiles_along(&route, m, z0, z1)
    } else {
        return Err("give an area: --around LAT,LON --radius-km R, --box W,S,E,N, or --along FILE --buffer-m M".into());
    };
    let estimate_mb = tiles.len() as f64 * TYPICAL_TILE_BYTES as f64 / 1e6;
    println!("{} tiles, zoom {z0} to {z1}, about {estimate_mb:.1} MB", tiles.len());
    if has(args, "--estimate") {
        return Ok(());
    }
    if tiles.len() > MANY && !has(args, "--many") {
        return Err(format!("{} tiles is a lot; add --many if that is what you meant", tiles.len()));
    }
    let progress = has(args, "--progress");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .user_agent(concat!(
            "downrange-tiles/",
            env!("CARGO_PKG_VERSION"),
            " (+https://github.com/joeyheo/downrange)"
        ))
        .build()
        .into();
    let mut got: Vec<(Tile, Vec<u8>)> = Vec::with_capacity(tiles.len());
    let (mut missing, mut failed, mut bytes) = (0usize, 0usize, 0usize);
    for (i, t) in tiles.iter().enumerate() {
        let tms_y = (1u32 << t.z) - 1 - t.y;
        let u = url
            .replace("{z}", &t.z.to_string())
            .replace("{x}", &t.x.to_string())
            .replace("{-y}", &tms_y.to_string())
            .replace("{y}", &t.y.to_string());
        match get(&agent, &u) {
            Ok(Some(b)) => {
                bytes += b.len();
                got.push((*t, b));
            }
            Ok(None) => missing += 1,
            Err(e) => {
                failed += 1;
                eprintln!("{}/{}/{}: {e}", t.z, t.x, t.y);
                if i >= 20 && failed * 4 > i {
                    return Err(format!(
                        "{failed} of the first {} tiles failed; stopping. Check the network and the source.",
                        i + 1
                    ));
                }
            }
        }
        if progress {
            println!("progress {} {} {bytes}", i + 1, tiles.len());
            let _ = std::io::stdout().flush();
        }
        // Gentle with free services.
        std::thread::sleep(Duration::from_millis(25));
    }
    if got.is_empty() {
        return Err(format!("no tiles came back ({missing} not there, {failed} failed)"));
    }
    if let Some(dir) = opt(args, "--folder") {
        // Plain z/x/y files and a source.toml, for tools that want to work on the tiles
        // before packing (scripts/build-template-imagery.sh re-encodes them).
        let dir = Path::new(dir);
        for (t, b) in &got {
            let p = dir.join(t.z.to_string()).join(t.x.to_string());
            std::fs::create_dir_all(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            let ext = match pmtiles::TileType::sniff(b) {
                pmtiles::TileType::Png => "png",
                pmtiles::TileType::Webp => "webp",
                _ => "jpg",
            };
            std::fs::write(p.join(format!("{}.{ext}", t.y)), b).map_err(|e| e.to_string())?;
        }
        let toml = format!(
            "name = {:?}\ncredit = {:?}\nlicence = {:?}\nurl = {:?}\nzoom = [{z0}, {z1}]\n",
            about.name, about.attribution, about.licence, about.source
        );
        std::fs::write(dir.join("source.toml"), toml).map_err(|e| e.to_string())?;
        println!("done {} tiles in {}", got.len(), dir.display());
        return Ok(());
    }
    let pack = pmtiles::write(&got, &about)?;
    let part = out.with_extension("pmtiles.part");
    std::fs::write(&part, &pack).map_err(|e| format!("{}: {e}", part.display()))?;
    std::fs::rename(&part, &out).map_err(|e| format!("{}: {e}", out.display()))?;
    println!(
        "done {} tiles, {:.1} MB, in {}{}{}",
        got.len(),
        pack.len() as f64 / 1e6,
        out.display(),
        if missing > 0 {
            format!("; {missing} not there (no imagery)")
        } else {
            String::new()
        },
        if failed > 0 { format!("; {failed} failed") } else { String::new() },
    );
    Ok(())
}

/// One tile: `Ok(None)` when the server says there is none there.
fn get(agent: &ureq::Agent, url: &str) -> Result<Option<Vec<u8>>, String> {
    let mut last = String::new();
    for attempt in 0..3 {
        match agent.get(url).call() {
            Ok(mut r) => {
                let b = r.body_mut().read_to_vec().map_err(|e| e.to_string())?;
                // Some servers answer a missing tile with an empty image or an HTML page.
                if b.len() < 100 || pmtiles::TileType::sniff(&b) == pmtiles::TileType::Unknown {
                    return Ok(None);
                }
                return Ok(Some(b));
            }
            Err(ureq::Error::StatusCode(404)) | Err(ureq::Error::StatusCode(204)) => return Ok(None),
            Err(e) => {
                last = e.to_string();
                std::thread::sleep(Duration::from_millis(400 * (attempt + 1)));
            }
        }
    }
    Err(last)
}

fn pack(args: &[String]) -> Result<(), String> {
    let (Some(dir), Some(out)) = (args.first(), args.get(1)) else { usage() };
    let img = Imagery::open(Path::new(dir))?;
    let files = img.folder_tiles();
    if files.is_empty() {
        return Err(format!("{dir}: no tiles in it (z/x/y.jpg, .png or .webp)"));
    }
    let mut tiles = Vec::with_capacity(files.len());
    for (t, p) in files {
        tiles.push((t, std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?));
    }
    let about = About {
        name: opt(args, "--name").map(str::to_string).unwrap_or_else(|| img.name.clone()),
        attribution: img.credit.clone(),
        licence: img.licence.clone(),
        source: img.source.clone(),
        description: String::new(),
    };
    let bytes = pmtiles::write(&tiles, &about)?;
    std::fs::write(out, &bytes).map_err(|e| format!("{out}: {e}"))?;
    println!(
        "{} tiles, zoom {} to {}, {:.2} MB in {out}",
        tiles.len(),
        img.min_zoom,
        img.max_zoom,
        bytes.len() as f64 / 1e6
    );
    Ok(())
}

fn info(args: &[String]) -> Result<(), String> {
    let Some(p) = args.first() else { usage() };
    let img = Imagery::open(Path::new(p))?;
    println!("name     {}", img.name);
    println!("credit   {}", img.credit);
    if !img.licence.is_empty() {
        println!("licence  {}", img.licence);
    }
    println!("zoom     {} to {}", img.min_zoom, img.max_zoom);
    if let Some(b) = img.bounds {
        println!(
            "area     {:.5}, {:.5} to {:.5}, {:.5} (west, south, east, north)",
            b.west, b.south, b.east, b.north
        );
        let (lat, _) = b.centre();
        println!("sharpest {:.1} m per pixel", img.sharpest_m(lat));
    }
    if Path::new(p).is_file() {
        let pack = downrange_maps::Pack::open_file(Path::new(p))?;
        println!("tiles    {} ({} stored)", pack.header.addressed_tiles, pack.header.tile_contents);
    }
    Ok(())
}
