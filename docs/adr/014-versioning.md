# ADR-014: Explicit version numbers for everything written or sent

Status: accepted, 2026-11-23

## Context

The alpha will leave mission files and recordings on other people's disks. A later release has to recognise them. The daemon and the workstation are separate programs and can be mismatched.

## Decision

One integer per format: stream protocol, mission schema (also the configuration format), recording format. Analysis components carry their own ids. All constants live in `downrange-core/src/version.rs`. A reader refuses anything newer than it knows, reads anything older it still can, and never guesses. Different analysis models on replay are reported, not refused, because raw frames can always be decoded.

Full policy and the tests: `docs/09-versioning.md`.

## Alternatives

- Semantic version of the application only. Rejected: the formats change at different times, and a recording should say what it is without reference to a release history.
- Feature negotiation on the stream. Deferred: the two programs ship together, so exact match is enough until third-party clients exist.

## Revisit when

A third-party client depends on the stream, or the first format change has to keep old recordings readable.
