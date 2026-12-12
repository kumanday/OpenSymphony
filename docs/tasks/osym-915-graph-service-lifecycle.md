---
id: OSYM-915
title: Graph service lifecycle
milestone: 'M4.2: Native graph storage'
priority: 2
estimate: 8
blockedBy:
- OSYM-914
blocks:
- OSYM-916
- OSYM-917
- OSYM-924
areas:
- memory
parent: null
---

## Summary

Serialize mutations with generation publication and scoped reads over a shared database.

## Scope

### In scope

- Graph service lifecycle and regression coverage for memory.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Serialize mutations with generation publication and scoped reads over a shared database.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Interrupt a writer and reopen to the last committed generation.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Interrupt a writer and reopen to the last committed generation.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/ladybug-memory-architecture.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
