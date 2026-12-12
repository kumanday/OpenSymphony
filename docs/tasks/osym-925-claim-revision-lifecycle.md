---
id: OSYM-925
title: Claim revision lifecycle
milestone: 'M4.4: Semantic engineering memory'
priority: 2
estimate: 5
blockedBy:
- OSYM-924
blocks:
- OSYM-922
- OSYM-926
- OSYM-935
areas:
- memory
parent: null
---

## Summary

Store independent statements with supersession, conflict and expiry.

## Scope

### In scope

- Claim revision lifecycle and regression coverage for memory.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Store independent statements with supersession, conflict and expiry.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Supersede one statement and retrieve the prior revision with its evidence.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Supersede one statement and retrieve the prior revision with its evidence.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/semantic-project-memory.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
