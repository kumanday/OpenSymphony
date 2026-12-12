---
id: OSYM-930
title: HTML in Canvas drawing
milestone: 'M4.5: Shared canvas engine'
priority: 3
estimate: 8
blockedBy:
- OSYM-929
blocks:
- OSYM-931
areas:
- ui-core
parent: null
---

## Summary

Render interactive pooled HTML with Canvas 2D and positioned DOM parity.

## Scope

### In scope

- HTML in Canvas drawing and regression coverage for ui-core.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Render interactive pooled HTML with Canvas 2D and positioned DOM parity.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Exercise native and forced overlay rendering at both device scales.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Exercise native and forced overlay rendering at both device scales.
- Run `npm run type-check && npm test` and include the relevant output.

## Context

Read the [specification](../specs/graph-visualization-engine.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
