# ADR-001: Primary implementation language

**Status.** Accepted.

**Context.** The daemon parses untrusted bytes from radios and networks, runs several threads, and must not corrupt a recording. One developer maintains it.

**Decision.** Rust (stable) for the daemon, core, flight module, generator and first UI. C ABI and sockets for interop. Python stays outside the acquisition and analysis path.

**Alternatives.** C++20: same performance, larger ecosystem for Qt and numerics, memory safety by discipline and sanitizers. C: smallest runtime, most manual. Python: fastest to write, wrong for the hot path.

**Rationale.** The parser and IPC decoder face hostile input. Bounds checks and ownership remove a class of bugs there. `cargo` gives one build command on three operating systems. Data races between the rx, recorder, decoder and client threads are compile errors.

**Consequences.** Smaller pool of aerospace engineers who can contribute. Numerical libraries are thinner than Eigen or SciPy. The UI pins Rust 1.95 because eframe 0.37 requires it.

**Risks.** Qt shops may not adopt a Rust codebase. Mitigated by the socket protocol: a C++ client needs no Rust.

**Evidence.** The workspace has no `unsafe`. 70 tests pass, including a 200,000-buffer parser fuzz and every single-bit corruption of a frame. Measured throughput is in `docs/05-benchmarks.md`.

**Revisit when.** A required library exists only in C++ and can't sit behind a process or C boundary, or contributors consistently bounce off the language.
