---
id: OSYM-919
title: Verified graph activation
milestone: 'M4.3: Migration and project seeding'
priority: 2
estimate: 8
blockedBy:
- OSYM-917
- OSYM-918
blocks:
- OSYM-920
areas:
- migration
parent: null
---

## Summary

Stage and verify the graph before atomic activation with a verified backup.

## Scope

### In scope

- Verified graph activation and regression coverage for migration.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Stage and verify the graph before atomic activation with a verified backup.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Interrupt import twice and verify restart preserves both the existing instance and historical IDs.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Interrupt import twice and verify restart preserves both the existing instance and historical IDs.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/ladybug-memory-architecture.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
