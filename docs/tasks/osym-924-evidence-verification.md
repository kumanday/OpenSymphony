---
id: OSYM-924
title: Evidence verification
milestone: 'M4.4: Semantic engineering memory'
priority: 2
estimate: 5
blockedBy:
- OSYM-923
- OSYM-915
blocks:
- OSYM-921
- OSYM-925
areas:
- memory
parent: null
---

## Summary

Distinguish review concerns, source assertions and observed results.

## Scope

### In scope

- Evidence verification and regression coverage for memory.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Distinguish review concerns, source assertions and observed results.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Compare an unresolved review and a changed test without fabricating rationale.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Compare an unresolved review and a changed test without fabricating rationale.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/semantic-project-memory.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
