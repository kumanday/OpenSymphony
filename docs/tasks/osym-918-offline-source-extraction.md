---
id: OSYM-918
title: Offline source extraction
milestone: 'M4.3: Migration and project seeding'
priority: 2
estimate: 5
blockedBy:
- OSYM-914
blocks:
- OSYM-919
areas:
- migration
parent: null
---

## Summary

Inventory local and registered stores, export database-only records and verify digests offline.

## Scope

### In scope

- Offline source extraction and regression coverage for migration.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Inventory local and registered stores, export database-only records and verify digests offline.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Extract an archived project without contacting Linear and verify every source is accounted for.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Extract an archived project without contacting Linear and verify every source is accounted for.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/ladybug-memory-architecture.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
