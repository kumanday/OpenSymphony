---
id: OSYM-920
title: Archived evidence recapture
milestone: 'M4.3: Migration and project seeding'
priority: 2
estimate: 8
blockedBy:
- OSYM-919
blocks:
- OSYM-921
areas:
- memory
parent: null
---

## Summary

Read known PRs and bounded discovery results, inspect local Git and archive-aware tracker records.

## Scope

### In scope

- Archived evidence recapture and regression coverage for memory.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Read known PRs and bounded discovery results, inspect local Git and archive-aware tracker records.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Deny tracker access and verify PR evidence remains available without unarchiving tasks.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Deny tracker access and verify PR evidence remains available without unarchiving tasks.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/ladybug-memory-architecture.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
