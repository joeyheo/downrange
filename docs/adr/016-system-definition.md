# ADR-016: A system definition, separate from layout and telemetry

Date: 2026-11-24. Status: accepted. Implemented in `crates/downrange-core/src/system.rs`.

## Context

Downrange had three files that each knew a piece of the machine: the mission file (how telemetry is packed), the layout (where things are drawn), and, inside the layout, a schematic made of shapes with channel names on them. Nothing knew that a valve is a thing with two ports, that it sits between a tank and a pump, or which channel is its position. Monitoring could not ask "which component does this channel belong to", and a second diagram of the same system meant drawing it again.

## Decision

A fourth file, the system definition, describes what the machine is: components with stable ids and types, typed ports, connections with a kind, telemetry bindings with units, model-based checks, requirements. It holds no positions and no packet layouts.

- **Ids, not labels.** Everything refers to components by id. Names can change freely.
- **Kinds of relationship are kept apart.** Material, electrical, signal, mechanical and logical connections are different kinds, and none of them is read as "causes". Containment is a separate tree (`parent`).
- **Physical loops are valid.** Only computational dependencies must be acyclic, and a check cannot make a cycle because it reads channels and writes none.
- **Layout is elsewhere.** A diagram is a widget that names a system file and stores positions by component id. The same definition can be drawn several ways.
- **Validation is explicit.** Nine error kinds (`ErrorKind`), each with a message naming the id involved. A definition is validated alone, and again against a mission ("bound"), where every channel must exist and stated units must have the same dimension.
- **Small on purpose.** Ten component types, five media, five connection kinds. No inheritance, no templates, no equations beyond the existing expression language.

## Alternatives considered

- *Extend the layout's schematic items with ports and connections.* Rejected: it keeps the model inside one drawing.
- *Put components in the mission file.* Rejected: one mission (a telemetry format) is used by several systems, and one system can be fed by several missions later.
- *Adopt DEXPI as the internal model.* Rejected for now: far larger than needed, XML, and built for plant engineering exchange rather than for runtime monitoring. Its shape (tagged equipment, nozzles, connections, instrumentation) is followed so that an importer is plausible. No compatibility is claimed.
- *Modelica or an equation-based model.* Rejected: a solver and a language. External models come in through a process boundary instead (ADR-017).

## Consequences

- The old `schematic` widget stays as a legacy drawing mode. Layouts that use it load unchanged. Nothing converts a schematic into a system definition.
- A recording made with a system definition carries its text. Replay and evaluation need nothing else.
- Checks and requirements live in the system file, so they are versioned with the thing they are about (`revision`).
- One vehicle, one system definition. Hierarchies of systems are not modelled beyond `parent`.

## Revisit when

A real system needs component types that are not in the list more than occasionally, or two missions must feed one system.
