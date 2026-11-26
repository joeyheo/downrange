# ADR-019: Browser console as plain HTML and JavaScript, served by the daemon

Status: accepted. 2026-11-24.

## Context

Joey asked for "a web version up and running" and for a first-run flow where a user uploads a
CSV. The desktop workstation is egui, native. Two ways to get into a browser:

1. Compile the egui workstation to WebAssembly and bridge its TCP stream to a WebSocket.
2. Write a small web client and have the daemon serve it.

## Decision

Option 2. The daemon serves three embedded files and a JSON API on a loopback address. Data
goes to the browser as server-sent events. The setup flow posts the CSV to the same server.

## Why

- **It could be tested where it was written.** The build machine had no WebAssembly target and
  could not fetch one. Shipping a port that was never run would break the project's own rule.
- **Nothing for the user to install or build.** One binary. `--web`, open a URL.
- **It behaves like a web page.** Text selects, the page zooms, a phone-width window reflows.
  A canvas-only wasm UI does none of that well.
- **File upload is native to a browser.** The setup flow is mostly a form.
- **No new dependency.** Server-sent events are plain HTTP. The HTTP server is about 400 lines
  on `std::net`. WebSocket would need a handshake library or SHA-1 and Base64 written here.
  Data only flows one way, so nothing is lost.

## Cost

- **A second renderer.** Nine of 17 widget kinds are drawn. Each new desktop widget is now a
  decision about the browser too. The layout file is the contract between them.
- **Features the desktop has and this doesn't:** edit mode, windows, pan and zoom, unit
  conversion, translations, the system diagram.
- **Hand-written HTTP.** Small, bounded and tested over real sockets, but it is ours to keep
  correct. It is not exposed beyond loopback.

## Security position

- Loopback bind only, checked in code, no flag to widen it.
- Host header must be a loopback name. This closes DNS rebinding.
- State-changing requests need a custom header, which a cross-site page can't send without a
  preflight the server never answers. An Origin that isn't loopback is refused.
- Request head 16 kB, JSON bodies 8 MB, CSV 256 MB, 32 connections, 10 s read timeout, 2 s
  write timeout on streams.
- `Content-Security-Policy: default-src 'self'`. The pages reference no external address; a
  test checks that.
- No route sends anything toward a vehicle.

## Addendum, same day: the hosted version

Joey asked for a version hosted on a free platform. A daemon on a public address would break
"no unauthenticated telemetry service on an external network". So the hosted version has no
daemon. The engine, not the interface, is compiled to WebAssembly (`downrange-wasm`): CSV import,
templates, frame packing, decode and limits. The page script is the same file; it calls the
engine in the tab in place of the daemon over HTTP.

This became possible after the standard library was built from source for the wasm target on
the build machine. The reasons for a hand-written page over a wasm build of the egui
workstation still stand, and the first reason (could not be tested) no longer does. If the
widget gap is not closed by docs/briefs/phase7-full-web.md, that choice should be reopened.

## Revisit when

- Authentication exists. Then remote viewing and a hosted instance become possible.
- The widget gap hurts. A wasm build of the workstation could then serve the heavy widgets
  inside this page, or replace it.
