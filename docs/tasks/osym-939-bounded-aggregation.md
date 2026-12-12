---
id: OSYM-939
title: Bounded aggregation
milestone: 'M4.8: Operational intelligence'
priority: 3
estimate: 5
blockedBy:
- OSYM-938
blocks:
- OSYM-944
areas:
- graph
parent: null
---

## Summary

Aggregate named groups with coverage and cap total labels at 80.

## Scope

### In scope

- Bounded aggregation and regression coverage for graph.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Aggregate named groups with coverage and cap total labels at 80.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Filter a 20000-node scene without its bundle root and hover a 5000-neighbor hub.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Filter a 20000-node scene without its bundle root and hover a 5000-neighbor hub.
- Run `npm run type-check && npm test` and include the relevant output.

## Context

Read the [specification](../specs/graph-visualization-engine.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
