# ADR-006: Scientific plotting architecture

**Status.** Accepted for v0.

**Context.** Phase I planned a custom wgpu line renderer in the first two weeks because CPU-tessellated plots slow down at hundreds of thousands of points.

**Decision.** Decimate on the CPU to at most 4 points per pixel column (first, min, max, last, in time order) and hand the result to egui_plot. No custom renderer yet.

Engineering rules, all tested: an extreme value is never dropped at any zoom; a time gap or a non-finite value breaks the line; the plot header states samples in view, points drawn, and gap count; time is 64-bit integer microseconds until the final conversion.

**Alternatives.** Custom wgpu renderer: needed for millions of visible primitives, weeks of work on three GPU backends. LTTB or MinMaxLTTB: better-looking lines, can drop extremes unless combined with min/max. Every-Nth subsampling: hides transients, rejected.

**Rationale.** With decimation the renderer sees a few thousand points whatever the data size. The cost that remains is the range scan, and it's measured.

**Consequences.** Line plots only. Scatter, heatmap and 3D need something else later.

**Risks.** Direct scan cost grows with samples in view.

**Evidence.** One trace, one thread: 100k samples 0.57 ms, 1 M samples 9.0 ms, 10 M samples 52.6 ms, output 3,900 to 7,000 points at 1,920 columns. A single-sample spike among 1,000,000 survives decimation to 100 columns.

**Roadmap.** (1) Remove the per-sample 128-bit divide. (2) Min/max pyramid, levels of 2^k samples built at append, when a workload exceeds about 300,000 samples in view per trace. (3) A wgpu renderer for what decimation can't fix.

**Revisit when.** egui_plot draw time for 6 traces of about 8,000 points exceeds 4 ms on the reference laptop (not yet measured), or a required plot type isn't a line.
