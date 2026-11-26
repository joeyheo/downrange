# ADR-018: Supervisory commanding. Design and threat model. Not implemented

Date: 2026-11-24. Status: proposed. **No code implements any of this. Downrange is read-only.**

## Why write this now

A console that shows valves will be asked to open them. The answer today is no. This records what "yes" would require, so it is not improvised later.

## What Downrange would and would not be

It would be a **supervisory requester**: it asks a controller that already exists to do something the controller already knows how to do. It would not be the controller, would not close a control loop, would not implement an interlock, and would not be the thing that keeps anyone safe. A hard-wired or independently validated safety system must be able to refuse or override every request, and must work with Downrange switched off.

## Architecture

```
operator ── workstation ──(request)──▶ command service ──(adapter)──▶ site controller ──▶ hardware
                 ▲                           │   ▲                         │
                 └──── state, results ───────┘   └──── acknowledgement ────┘
                                                        independent safety system (not Downrange)
```

- **Command service**: a third process, separate from the daemon (which stays read-only) and from the workstation (which stays a viewer). Only it holds an outbound path. Not started unless configured.
- **Command definitions** live with the system definition: id, target component, arguments with ranges and units, a hazard class, preconditions as expressions over telemetry, and the telemetry that proves it took effect.
- **Two-step for hazardous classes**: arm, then execute within a time window, by the same or a second operator according to class.
- **Verification from telemetry**: a command is "sent", then "acknowledged" by the controller, then "verified" when the stated telemetry condition holds, or "failed" when it does not within a stated time. Borrowed from Yamcs's command verifiers and COSMOS's hazardous flag.

## Requirements the design must meet

| Topic | Rule |
|---|---|
| Identity | Every request carries an authenticated operator. Local OS user at minimum; site identity provider where one exists. No shared accounts |
| Authorization | Per command class and per system, granted outside the layout and system files. A file can never grant itself authority |
| Provenance | Request id, operator, workstation, software version, system revision, the screen it came from |
| Validation | Argument ranges and units, preconditions evaluated on fresh telemetry only. Stale or invalid inputs refuse the command |
| Stale state | The operator's view must be newer than a stated age, and the request states the telemetry time it was based on. The service refuses if the world has moved |
| Duplicates | Request ids are idempotent. A retry of the same id is never a second actuation |
| Communication failure | Unknown outcome is its own state. No automatic retry of anything hazardous |
| Replay isolation | A daemon in replay mode, and a workstation attached to one, cannot reach the command service. Enforced by the service, which only accepts requests bound to a live run id |
| Environments | Simulation, development and operations are separate configurations with separate credentials, and the window shows which one it is, always |
| Audit | Append-only record of every request, decision, acknowledgement and verification, written before the request leaves, stored with the run |
| Automation | No plug-in, model or language model may originate a command. Requests come from an authenticated person's input |

## Threat model

| Threat | Mitigation |
|---|---|
| A layout or system file from elsewhere adds a button that commands hardware | Files can describe commands. Only the command service's own configuration, edited on the machine, enables them |
| Malware or another local user sends requests to the service | Authenticated local channel, per-user credentials, loopback only |
| An operator acts on a frozen screen | Freshness checks on both sides, visible stale states, request carries telemetry time |
| Replay mistaken for live | Mode shown in every window; service refuses non-live run ids |
| A plug-in or model output triggers an action | No programmatic request path exists. Human input events only |
| Double actuation after a network hiccup | Idempotent ids; unknown outcome is surfaced, not retried |
| Downrange crashes mid-sequence | Downrange holds no sequence state that hardware depends on. The controller owns sequences |
| Tampering with the audit record | Hash-chained entries. Out of scope: an attacker with root on the machine |
| Supply chain | Reproducible builds and signed releases before any commanding release. Not in place today |

## What must exist before any implementation

1. A written safety case from the first site that wants this, naming the independent safety system.
2. Signed releases.
3. An interaction test suite that drives every commanding screen by input events.
4. A mock controller, and all development against it only.

## Not in scope, ever

Ignition and other one-way hazardous functions from a general-purpose console, software interlocks that people rely on for safety, and closed-loop control.
