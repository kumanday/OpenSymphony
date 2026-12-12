---
id: OSYM-926
title: Dependency guidance
milestone: 'M4.4: Semantic engineering memory'
priority: 2
estimate: 5
blockedBy:
- OSYM-925
- OSYM-916
blocks:
- OSYM-927
areas:
- memory
parent: null
---

## Summary

Compile scoped handoffs and verified guidance within 800 added tokens.

## Scope

### In scope

- Dependency guidance and regression coverage for memory.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Compile scoped handoffs and verified guidance within 800 added tokens.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Recheck pending predecessors before editing and send only the delta on resume.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Recheck pending predecessors before editing and send only the delta on resume.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/semantic-project-memory.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
