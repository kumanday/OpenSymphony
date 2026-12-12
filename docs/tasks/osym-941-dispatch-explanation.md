---
id: OSYM-941
title: Dispatch explanation
milestone: 'M4.8: Operational intelligence'
priority: 3
estimate: 5
blockedBy:
- OSYM-938
- OSYM-912
blocks:
- OSYM-942
areas:
- orchestrator
parent: null
---

## Summary

Publish scheduler-owned eligibility and recovery reasons.

## Scope

### In scope

- Dispatch explanation and regression coverage for orchestrator.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Publish scheduler-owned eligibility and recovery reasons.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Saturate capacity and confirm an unblocked task still displays the scheduler reason.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Saturate capacity and confirm an unblocked task still displays the scheduler reason.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/graph-visualization-engine.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
