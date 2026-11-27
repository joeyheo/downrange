# The web version

Status: on `main`, not in a release. Built and driven in headless Chromium by a script. Not
hosted anywhere yet: that takes one of the steps under "Putting it online", and they are yours.

## The console in your browser

The website's [/app/](https://downrange.site/app/) is the desktop console itself, compiled to
WebAssembly. Same pages, plots, sequence, clocks, procedure, limits and 3-D view. It plays the
rocket template's flight from a recording of what the daemon sent the console (`site/rocket.drstream`),
so the top bar says REPLAY. It loops after 150 s.

What it doesn't do yet: open your own files, take live input, or show the start screen. On a
phone the procedure panel starts closed. It draws with WebGPU where the browser has it and WebGL
otherwise. About 3 MB to download.

To build it: `scripts/build-site.sh` (it needs `wasm-bindgen` at the version in `Cargo.lock`; the
script says how to get it). To record the flight again after the stream format changes:
`cargo build --release && python3 scripts/record-stream.py`.

## The CSV import page

There are two more browser versions, for importing a CSV. They share one page script and one layout format.

| | Hosted (static) | Local (`--web`) |
|---|---|---|
| Where the work happens | In the visitor's tab, as WebAssembly | In `downranged` on your computer |
| Needs a server | No. A folder of 6 files, 1.3 MB | The daemon, on loopback |
| Import a CSV, pick pages | Yes | Yes |
| Replay | Yes, with pause, speed and seek | Yes, at recorded speed |
| Live data | No | Yes: UDP, or text through `downrange-feed` |
| Recording | No | Yes |
| Limits and alarms | Yes | Yes |
| Derived channels, analysis, model checks | No | Yes |
| Widgets drawn | 9 of 17 | 9 of 17 |
| Where your file goes | Nowhere. It is read in the tab | Your disk |

This page is about the hosted one. The local one is in [16-first-run.md](16-first-run.md).

## What a visitor can do

1. Open the page. Drop a CSV, or press the button for the built-in made-up hot-fire log.
2. Check the proposal: names, units, types, what was left out and why.
3. Pick pages and open the dashboard.
4. Play, pause, change speed (0.25, 1, 4, 16 times), drag the slider to any time.
5. Download `mission.toml`, `layout.toml` and `import-report.json`. Desktop Downrange opens them.

Seeking replays from the start of the file, so the alarm state at any time is what it would
have been. On the 6,000-row sample that takes well under a frame.

## Why nothing is uploaded

There is no server to upload to. The host hands out six static files and never hears from the
page again. The engine is a WebAssembly module with no imports: it has no way to call the
network, the disk or the page. CI checks that the module has no import section, and the
browser test checks that every request the page makes goes to its own host.

That is also why this version can be public without a login. The rule "no unauthenticated
telemetry service on an external network" holds because no telemetry service exists here.

## What runs in the tab

The same Rust code as the desktop for: the CSV reader and proposer, the page templates, the
frame packer, the mission decoder and the limit checker. Tested natively and in the browser.

Not in the tab yet: derived channels, analysis modules, model-based checks, recordings
(`.mcap`), live input, and the eight widget kinds that need the desktop (map, trajectory,
globe, attitude, camera, schematic, system diagram, timeline).

Limits: 64 MB of CSV. A channel with more than 20,000 new samples in one step is thinned for
display. Close the tab and the project is gone unless you downloaded it.

## Building it

```
rustup target add wasm32-unknown-unknown
scripts/build-site.sh
python3 -m http.server -d site-dist 8080 --bind 127.0.0.1
```

Open `http://127.0.0.1:8080`. CI builds the same folder on every push and keeps it as the
artifact `downrange-site`.

## Putting it online

It is a folder of static files. Anything that serves files will do. Three free ways, none of
which have been tried from this repository yet:

**Cloudflare Pages, drag and drop.** Works while the repository is private.
1. Download the `downrange-site` artifact from the latest CI run on GitHub (Actions, pick the run,
   Artifacts).
2. In the Cloudflare dashboard: Workers & Pages, Create, Pages, "Upload assets".
3. Drop the folder or the zip. You get a `*.pages.dev` address.
The free plan allows 500 deployments a month and 20,000 files a site, per Cloudflare's limits
page as read on 2026-11-24.

**Netlify Drop.** Same idea: drag the folder onto their drop page.

**GitHub Pages.** On a free GitHub account Pages only works for a public repository.
1. Make the repository public (your decision; it is private today).
2. Settings, Pages, Source: "GitHub Actions".
3. Actions, "pages", "Run workflow".
The address is `https://<owner>.github.io/<repo>/`, or your own domain once it's set under
Settings, Pages, "Custom domain". Downrange's own site is at https://downrange.site/.

Whichever you pick, the page works under any path. It uses relative addresses only.

## Testing it

```
python3 scripts/site-smoke.py http://127.0.0.1:8080 out-dir
```

Needs Playwright. It loads the sample, switches a limit on, plays at 16 times, pauses, seeks
both ways, checks the three downloads are offered, and checks no request left the host. It is
not in CI.
