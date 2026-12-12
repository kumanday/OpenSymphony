---
id: OSYM-921
title: Budgeted knowledge synthesis
milestone: 'M4.3: Migration and project seeding'
priority: 2
estimate: 8
blockedBy:
- OSYM-920
- OSYM-924
blocks:
- OSYM-922
areas:
- memory
parent: null
---

## Summary

Reserve the maximum cost of each request using a dedicated extraction profile.

## Scope

### In scope

- Budgeted knowledge synthesis and regression coverage for memory.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Reserve the maximum cost of each request using a dedicated extraction profile.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Simulate timeout and restart while verifying the job stays within budget.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Simulate timeout and restart while verifying the job stays within budget.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/ladybug-memory-architecture.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
