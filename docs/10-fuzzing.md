# Fuzzing and dependency checks

Downrange parses bytes it did not produce in six places. Each has a fuzz entry point in `apps/downranged/src/fuzzing.rs`.

| Target | Input | Who can supply it |
|---|---|---|
| `wire` | One VTP datagram | Anything that can reach the UDP port |
| `raw` | One raw-framed datagram | Anything that can reach the UDP port |
| `datagrams` | A sequence of datagrams through framing, sequence and clock tracking, the store and the analysis module | Same |
| `mission` | A mission TOML file | Whoever supplies the file, or a recording that embeds one |
| `stream` | Client-stream messages | A daemon the workstation connects to |
| `recording` | An MCAP recording | Whoever supplies the file |

The first four were the "four parsers" on the Phase III list (wire, raw framing, mission, stream). `datagrams` and `recording` were added because the first reaches the estimator with hostile numbers and the second is a file format read through a third-party library.

## Two ways to run them

**Mutation test, stable toolchain.** An ordinary test. It starts from valid inputs, damages them (bit flips, truncation, extreme integers in length fields, NaN and infinity in numeric fields, splices, duplicated slices, hostile TOML fragments) and fails on a panic or on any single allocation over 256 MB.

```sh
cargo test --release -p downranged --test fuzz_smoke --test fuzz_recording          # 20,000 inputs per target, about 2 s
DOWNRANGE_FUZZ_ITERS=4000000 DOWNRANGE_FUZZ_SEED=1 cargo test --release -p downranged --test fuzz_smoke --test fuzz_recording
```

A failing input is saved to the temp directory and its path is printed.

**libFuzzer, nightly toolchain.** Coverage-guided. This is the real thing.

```sh
cargo install cargo-fuzz --locked
cargo +nightly fuzz run wire -- -max_total_time=3600
cargo +nightly fuzz run recording -- -max_total_time=3600 -malloc_limit_mb=5000 -rss_limit_mb=6000
```

`.github/workflows/fuzz.yml` runs every target for ten minutes weekly.

## What has actually been run

| Run | Result |
|---|---|
| Mutation test, 3 seeds x 4,000,000 inputs for `wire`, `raw`, `stream`; 1,000,000 for `mission`; 200,000 sequences for `datagrams`; 400,000 files for `recording`. Linux x86-64, 2026-11-23 | No panic. No allocation over 256 MB outside `recording`. Two findings in `recording`, below |
| libFuzzer | **Not run.** The development machine could not install a nightly toolchain. The targets compile against the same entry points but have never executed. First CI run pending |

The mutation test has no coverage feedback. It reaches far fewer states than libFuzzer. Passing it does not show the parsers are safe.

## Findings

**F1. A damaged recording can request up to 4 GB in one allocation. Open, upstream.**
`mcap` 0.26 reads strings through `binrw` 0.15, which reserves the full length given by a 32-bit prefix before reading. A corrupt length makes `downranged verify`, `replay` or `export` ask for up to 4,095 MB. On Linux and macOS the request is granted lazily, the read fails, and the file is reported as damaged. Where the system refuses (Windows with a small page file, a container with a memory limit) the process aborts. The live daemon never reads recordings, so acquisition is not affected. Not fixed: it needs a change upstream or a pre-scan of the file. `fuzz_recording` bounds it at 4 GB and is skipped on Windows. Only open recordings from sources you trust.

**F2. The MCAP reader could panic on a damaged chunk. Contained.**
An arithmetic panic inside `mcap`'s linear reader on some damaged files. `record::read_bytes` now catches it and returns "the recording is damaged in a way the MCAP reader cannot recover from". Found by the first 5,000 mutated files. To be reported upstream.

**F3. Duplicate frames hid upstream loss. Fixed.**
Found by the new accounting test, not by fuzzing. `seq_lost` was computed as gaps minus late frames, so every duplicated frame cancelled one lost frame. The tracker now remembers which sequence numbers are missing. A late frame either fills a gap (reordered) or is counted in the new `seq_dup` counter. See `wire::SeqTracker`.

**F4. A mission file with `store.capacity` under 64 and `retention_s` set panicked the loader. Fixed.**
Found by the fuzz smoke test on its first CI run, at input 119,669 with the default seed. The three hand-run seeds had missed it. `clamp` was called with a minimum above its maximum. The capacity now wins. Regression test: `a_capacity_below_the_minimum_buffer_with_retention_set_does_not_panic`.

## Dependency checks

`deny.toml` configures `cargo-deny`:

- **Licences.** Only permissive licences are allowed. An inventory with `cargo metadata` on 2026-11-23 found 452 third-party packages across all platforms, every one usable under MIT, Apache-2.0, BSD, ISC, Zlib, BSL-1.0, Unicode-3.0 or Unlicense, plus the OFL and Ubuntu font licences for egui's bundled fonts.
- **Advisories.** Any RustSec advisory fails the check. No exceptions are listed.
- **Banned crates.** HTTP, TLS and WebSocket clients and `webbrowser` may not appear in the tree. `webbrowser` did appear, through an egui default feature for opening links. That feature is now off.
- **Sources.** crates.io only. No git dependencies.

```sh
cargo install cargo-deny --locked
cargo deny check
```

CI runs it on every push. `Cargo.lock` is committed and every CI command uses `--locked`.

**`cargo-deny` runs in CI.** Result on commit `cef089e`, 2026-11-23: advisories ok, bans ok, licences ok, sources ok.
