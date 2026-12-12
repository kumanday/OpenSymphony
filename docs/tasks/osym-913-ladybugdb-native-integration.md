---
id: OSYM-913
title: LadybugDB native integration
milestone: 'M4.2: Native graph storage'
priority: 2
estimate: 5
blockedBy: []
blocks:
- OSYM-914
areas:
- memory
parent: null
---

## Summary

Pin the binding and native library, remove DuckDB and its build flags.

## Scope

### In scope

- LadybugDB native integration and regression coverage for memory.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Pin the binding and native library, remove DuckDB and its build flags.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Inspect the dependency tree, binary and clean installation on each target.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Inspect the dependency tree, binary and clean installation on each target.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/ladybug-memory-architecture.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
