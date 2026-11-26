# ADR-015: Downrange as a console platform

Date: 2026-11-24. Status: accepted.

## Context

The target is a control room: many monitors, dense plot walls, camera views, a P&ID, an organisation's own name on every screen. One program, not five tools side by side.

The first releases were one window with six plots. Getting from there to a control room is mostly a question of what the layout file can describe and how the workstation is put together, not of the daemon.

## Decision

1. **The layout file is the product surface.** Everything an organisation customises lives in it: pages, windows, widgets, brand, look, language. It has a format version (`downrange_layout`) from now on, and unknown keys are errors, so a console written today either loads later or says exactly why not.
2. **A console is a folder.** Paths in a layout are relative to the layout file. Layout, logo, fonts and 3-D model travel together.
3. **Widgets are the unit of extension.** Plots, schematics, cameras, maps and 3-D are all widgets on the same grid with the same edit controls. New capabilities arrive as widget kinds, not as new windows or modes.
4. **The workstation stays read-only.** A schematic shows valves. It does not operate them. Commanding needs authorization, interlocks and an audit log that have been validated on their own, and it needs a design review before any code. Until then there is no command path in any binary.
5. **Things the operator's computer does on a file's say-so need the operator's permission.** A mission file names a plug-in, never a command. A layout file names a camera address, and only this computer is contacted unless the operator allows more. The same rule will apply to anything added later.
6. **Every external source runs off the interface thread and shows when it is stale.** Telemetry, cameras, plug-ins. A frozen camera says FROZEN. A stopped stream says so. Nothing old may look current.
7. **No branding is forced.** With `[brand]` set, the window does not say Downrange.

## Consequences

- Layout files written before this ADR have no `downrange_layout` key and load as version 1.
- Video recording and replay will need the recorder, not just the workstation: frames have to be stored with vehicle time. That is a daemon change and a recording-format change, and it is not started.
- A schematic editor can be built on the existing edit mode, since a schematic is a widget.
- Speed claims need measurements. The dense consoles in the examples have been looked at, not profiled. Frame time with 40 plots on four monitors is unmeasured.

## Revisit when

A team asks to command hardware from a schematic, or a console needs more than about 50 live plots per window.
