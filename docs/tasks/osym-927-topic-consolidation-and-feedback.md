---
id: OSYM-927
title: Topic consolidation and feedback
milestone: 'M4.4: Semantic engineering memory'
priority: 2
estimate: 5
blockedBy:
- OSYM-926
blocks:
- OSYM-932
- OSYM-943
areas:
- memory
parent: null
---

## Summary

Recompute affected topics from accepted knowledge and record usage.

## Scope

### In scope

- Topic consolidation and feedback and regression coverage for memory.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Recompute affected topics from accepted knowledge and record usage.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Compare incremental and full rebuilds after a correction and verify private evidence stays private.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Compare incremental and full rebuilds after a correction and verify private evidence stays private.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/semantic-project-memory.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
