# How other systems are built, and what Downrange takes from them

Date: 2026-11-24. This is a working document, not a survey. Each statement is marked:

- **[doc]** read in the vendor's or project's own documentation on that date (link given)
- **[general]** widely known about the product, **not verified** from a primary source in this pass

Nothing here is a benchmark. No product was installed or run.

## Sift

Source: https://www.siftstack.com/about/faq

- **[doc]** Deployment: cloud SaaS, hybrid, and on-premises, with air-gapped environments mentioned for defense use.
- **[doc]** Ingestion: Protobuf, Influx line protocol, CSV, TDMS and MQTT, with gRPC streaming; REST, GraphQL and gRPC APIs; Python, Rust and Go clients.
- **[doc]** A Rule is a CEL expression evaluated during ingestion, with stateful functions. Rules are versioned.
- **[doc]** A Calculated Channel derives a signal from other channels with a CEL expression, and can feed rules.
- **[doc]** A Report evaluates rules against a run and collects results; templates apply the same rules across runs. Annotations carry pass, fail or flag.
- The FAQ does not mention requirements traceability, video, or sending commands.

What it means for Downrange: rules-as-expressions over runs is the same idea as Downrange's derived channels, checks and requirements. Sift is a data platform people send data to. Downrange is a program on the test engineer's own computer with no server. That is the difference worth keeping, not the rule engine.

## OpenC3 COSMOS

Sources: https://docs.openc3.com/ , https://github.com/OpenC3/cosmos , https://docs.openc3.com/docs/tools/limits-monitor

- **[doc]** A command and control system: "send commands to and receive data from" embedded targets. Containerized microservices. Scripting in Ruby and Python.
- **[doc]** Telemetry and commands are defined in text configuration per target.
- **[doc]** Limits are defined per telemetry item in named, system-wide limits sets, with one set active at a time. A Limits Monitor tool lists items out of limits and keeps a log of changes.
- **[doc]** Script Runner executes test procedures, highlighting each line. The scripting API has `cmd`, `cmd_no_hazardous_check`, `check`, `check_tolerance` and similar: commands carry a hazardous flag that the normal path asks about.
- **[doc]** Licence: AGPL v3 with addenda; there is a commercial Enterprise edition.
- **[general]** Screens are built from a widget language in text files. Not re-read in this pass.

What it means: COSMOS already does command and control well, with hazardous-command confirmation and scripting. Downrange should not try to out-COSMOS it. Two ideas are taken: named limits sets (backlog, Downrange has one set), and the fact that a hazardous flag belongs to the command definition, not to the screen (ADR-018).

## Yamcs

Sources: https://docs.yamcs.org/ , https://docs.yamcs.org/yamcs-server-manual/mdb/ , https://docs.yamcs.org/pymdb/

- **[doc]** The Mission Database describes telemetry and commands, organized by space system, with terminology close to XTCE. Yamcs loads XTCE natively. PyMDB generates it from Python.
- **[doc]** Algorithms compute derived parameters (JavaScript, Python, Java). Alarms are part of the database. Commands have verifiers that confirm execution from telemetry.
- **[doc]** An archive stores telemetry and command history, with replay (speed control, pause, resume) and completeness indexes.
- **[doc]** Server manual sections: data links, processors, commanding, activities, timeline, security.

What it means: the mission database as one hierarchical definition of "what the system is, in telemetry terms" is the closest prior art to Downrange's mission file. XTCE is the interchange format to import from. Command verifiers (a command is not done until telemetry says so) are the right model for any future commanding (ADR-018).

## NASA Open MCT

Source: https://nasa.github.io/openmct/documentation/

- **[doc]** A web framework configured declaratively and extended through plugins, with tutorials for integrating telemetry sources and a user guide for composing views.
- **[general]** It is a visualization layer: it does not store telemetry or send commands itself; a time conductor gives every view one time context; condition sets style objects from telemetry. Not verified in this pass.

What it means: one time context for every view is the idea Downrange needs for replay (a shared timeline with seeking), and does not have yet.

## Foxglove

Source: https://docs.foxglove.dev/

- **[doc]** Records and reads MCAP through an SDK (C++, Python, Rust); opens local MCAP, ROS bag and ULog files; connects to live data; desktop app for Linux, Windows and macOS.
- **[doc]** Panels in shareable layouts; user scripts; extensions; playback and a comparison mode with adjustable offsets between sources.
- **[general]** Compressed video as a message type played back in step with other topics. The index page lists video export; the message schema was not re-read in this pass.

What it means: MCAP with video as ordinary timestamped messages is the proven way to do what Downrange's camera roadmap item needs. No private format is required. See `standards.md`.

## NI VeriStand, TestStand, LabVIEW

Sources: https://www.ni.com/docs/en-US/bundle/veristand/page/create-stimulus-profile.html , https://www.ni.com/docs/en-US/bundle/veristand/page/create-real-time-sequence.html

- **[doc]** VeriStand: a system definition file describes the target's channels, hardware and models and is deployed to a real-time target. Stimulus profiles act as the test executive on the host; real-time sequences deploy to the target and "can deterministically execute", reading and writing channels of the system definition. Profiles do logging and pass/fail analysis.
- **[doc]** TestStand steps can run VeriStand stimulus profiles and set model parameters.
- **[general]** VeriStand imports compiled models, including FMUs; LabVIEW is the graphical language underneath much of it. Not verified in this pass.

What it means: "system definition" in VeriStand means channels and hardware mapping for a real-time target. Downrange's system definition is about the physical structure and what should be true of it. Downrange does not execute on a real-time target and must not pretend to. Integrating beside these tools (reading what they already publish) is the plan, not replacing them.

## DewesoftX and Ignition

Not researched from primary sources in this pass.

- **[general]** DewesoftX: data acquisition software tied to Dewesoft hardware, with video synchronized to analog data and a math module.
- **[general]** Ignition: a SCADA platform with a tag model carrying quality, a symbol library for P&ID-style screens, role-based security, and module-based extension, built around OPC UA.

What is taken anyway, as a design principle well established in SCADA: every value has a quality, and the screen shows it.

## What Downrange must have to be usable (and now has, or does not)

| Need | State |
|---|---|
| Define telemetry without code | Yes: mission file |
| Derived values and limits | Yes |
| Rules over a run with pass/fail | Yes, this phase: requirements with four outcomes |
| A definition of the system that the displays and the rules share | Yes, this phase: system definition |
| One time context with seeking in replay | **No.** Replay streams forward at a speed. No seek |
| Recorded events and annotations in the file | **No.** Recomputed on replay |
| Video in step with data | **No.** Live view only |
| Import from XTCE, DBC, OPC UA | **No** |
| Users, roles, audit | **No**, and none needed while read-only and single-user |

## Where Downrange can differ, honestly

1. **One definition, used everywhere.** The same file draws the diagram, binds the telemetry, defines the model checks and states the requirements. The systems above keep these in separate places (displays, rules, procedures). This is the hypothesis this phase tests. Result: it works on one simulated loop. Whether it holds for a system with 500 components is unknown.
2. **Offline and local by construction.** No server, no account, no network. Several of the above can be deployed on-premises; none of them is a single program you unzip.
3. **Says what it does not know.** Four requirement outcomes, explicit data states on every component, ambiguity stated in diagnostic events. This is a design stance more than a feature, and the easiest one to lose.

None of these is a claim that the capabilities are new. Model-based fault detection, rules over runs and semantic plant models all exist elsewhere.
