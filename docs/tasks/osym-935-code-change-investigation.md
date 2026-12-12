---
id: OSYM-935
title: Code change investigation
milestone: 'M4.6: Knowledge and code experiences'
priority: 3
estimate: 5
blockedBy:
- OSYM-934
- OSYM-925
blocks:
- OSYM-936
areas:
- code-intelligence
parent: null
---

## Summary

Compare snapshots and overlays with affected tests and decisions.

## Scope

### In scope

- Code change investigation and regression coverage for code-intelligence.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Compare snapshots and overlays with affected tests and decisions.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Change a referenced function and verify overlays are scoped to the executing checkout.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Change a referenced function and verify overlays are scoped to the executing checkout.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/graph-visualization-design.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
