---
id: OSYM-916
title: Code snapshot persistence
milestone: 'M4.2: Native graph storage'
priority: 2
estimate: 8
blockedBy:
- OSYM-915
blocks:
- OSYM-917
- OSYM-926
- OSYM-934
areas:
- code-intelligence
parent: null
---

## Summary

Persist immutable snapshot membership, symbol versions, resolved calls and unresolved hints.

## Scope

### In scope

- Code snapshot persistence and regression coverage for code-intelligence.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Persist immutable snapshot membership, symbol versions, resolved calls and unresolved hints.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Rename a target and verify affected callers are resolved again while the original snapshot remains available.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Rename a target and verify affected callers are resolved again while the original snapshot remains available.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/ladybug-memory-architecture.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
