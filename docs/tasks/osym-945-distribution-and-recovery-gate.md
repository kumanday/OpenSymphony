---
id: OSYM-945
title: Distribution and recovery gate
milestone: 'M4.9: Release qualification'
priority: 2
estimate: 8
blockedBy:
- OSYM-943
- OSYM-944
blocks: []
areas:
- release
parent: null
---

## Summary

Verify version parity and signed clean startup.

## Scope

### In scope

- Distribution and recovery gate and regression coverage for release.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Verify version parity and signed clean startup.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Exercise backup restore and inspect the shipped binary and lockfile for DuckDB.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Exercise backup restore and inspect the shipped binary and lockfile for DuckDB.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/ladybug-memory-architecture.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
