---
id: OSYM-931
title: Accessible graph interaction
milestone: 'M4.5: Shared canvas engine'
priority: 3
estimate: 5
blockedBy:
- OSYM-930
blocks:
- OSYM-932
- OSYM-934
areas:
- ui-core
parent: null
---

## Summary

Separate preview, keyboard focus, selection and neighborhood.

## Scope

### In scope

- Accessible graph interaction and regression coverage for ui-core.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Separate preview, keyboard focus, selection and neighborhood.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Navigate by keyboard, pinch, pan and Escape with reduced motion and no lost focus.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Navigate by keyboard, pinch, pan and Escape with reduced motion and no lost focus.
- Run `npm run type-check && npm test` and include the relevant output.

## Context

Read the [specification](../specs/graph-visualization-engine.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
