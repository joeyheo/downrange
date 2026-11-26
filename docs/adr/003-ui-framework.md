# ADR-003: UI framework

**Status.** Provisional. The deciding experiment hasn't been run.

**Context.** The UI needs dense tables, many live plots, docking, multiple monitors, keyboard control, and eventually accessibility. The dependency tree should stay permissively licensed.

**Decision.** egui 0.37 with eframe (wgpu backend) and egui_plot 0.38 for the first UI.

**Alternatives compared.**

| Criterion | A. Rust + egui | B. Rust + Slint | C. C++ + Qt 6 / QML | D. Rust daemon + Qt/QML UI |
|---|---|---|---|---|
| Licence for an MIT/Apache project | MIT/Apache | GPLv3, or royalty-free with attribution and no embedded use, or paid | LGPLv3 core; some modules GPLv3-only for open-source users, Qt Graphs among them | Same as C |
| Toolchains | 1 | 1 | 1 (CMake + Qt) | 2 |
| Docking, multi-window | Community crates, viewports | Limited | Mature | Mature |
| Text, IME, native menus | Basic | Good | Best | Best |
| Accessibility | AccessKit, on by default in eframe, shallow | AccessKit | Mature | Mature |
| Plotting | egui_plot on CPU; fine after decimation | Bring your own | Qt Graphs or own RHI item | Same as C |
| UI development speed, measured here | 400 lines, worked first try | Not tried | Not tried | Not tried |
| Throughput, measured here | Not a bottleneck after decimation | Not tried | Not tried | Not tried |
| Professional familiarity | Low | Low | High | High |
| Plugin story | Rust or WASM | Rust | C++ plugins, QML | Mixed |

Sources checked this phase: Qt's licence obligations page and Qt Graphs module pages (GPLv3 or commercial); Slint's LICENSE.md (three licences, royalty-free excludes embedded); KDAB's CXX-Qt 0.7 release note (bridge macro stabilised, October 2024; `cxx-qt-lib` not yet 1.0); egui README and accessibility notes; eframe 0.37 `Cargo.toml` (`rust-version = 1.95`). The Qt Company has also announced a "Qt Bridge for Rust" beta. I haven't evaluated it.

**Rationale.** Licensing rules out Slint and GPL-only Qt modules for the core. Option D is the serious rival: it keeps the Rust daemon and buys Qt's UI maturity at the cost of a second toolchain. Because ADR-002 puts a socket between daemon and UI, D can be added later without touching the daemon.

**Consequences.** Docking, IME depth and screen-reader support are weaker than Qt. The custom look is easy; the native look is not available.

**Risks.** egui releases break APIs often (0.37 renamed panel and id APIs used here). Immediate mode redraws everything each frame, so idle CPU needs watching.

**Evidence.** One working screen. No comparative data.

**Experiment that settles it.** Rebuild the same three panels in QML against the TCP protocol. Compare frame time at 6 plots and 1 h window, idle CPU, cold start, binary size, lines, and hours. Three days.

**Revisit when.** That experiment shows a clear win for QML, or a user needs accessibility or IME that egui can't deliver.
