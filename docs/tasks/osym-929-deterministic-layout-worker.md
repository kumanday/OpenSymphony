---
id: OSYM-929
title: Deterministic layout worker
milestone: 'M4.5: Shared canvas engine'
priority: 3
estimate: 5
blockedBy:
- OSYM-928
blocks:
- OSYM-930
areas:
- graph
parent: null
---

## Summary

Use stable anchors and revisions for cluster, file and directional layouts.

## Scope

### In scope

- Deterministic layout worker and regression coverage for graph.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Use stable anchors and revisions for cluster, file and directional layouts.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Cross the 400 and 10000 node boundaries without losing names, coordinates or selection.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Cross the 400 and 10000 node boundaries without losing names, coordinates or selection.
- Run `npm run type-check && npm test` and include the relevant output.

## Context

Read the [specification](../specs/graph-visualization-engine.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
