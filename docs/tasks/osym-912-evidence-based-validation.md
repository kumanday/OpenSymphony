---
id: OSYM-912
title: Evidence based validation
milestone: 'M4.1: Runtime correctness'
priority: 2
estimate: 5
blockedBy: []
blocks:
- OSYM-940
- OSYM-941
areas:
- gateway
parent: null
---

## Summary

Distinguish completion from observed checks at a revision.

## Scope

### In scope

- Evidence based validation and regression coverage for gateway.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Distinguish completion from observed checks at a revision.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Complete a run with empty evidence and confirm its validation never reads passed.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Complete a run with empty evidence and confirm its validation never reads passed.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/semantic-project-memory.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
