---
id: OSYM-933
title: Knowledge reader
milestone: 'M4.6: Knowledge and code experiences'
priority: 3
estimate: 5
blockedBy:
- OSYM-932
blocks:
- OSYM-936
areas:
- graph
parent: null
---

## Summary

Show sources, exceptions and revision history in the rail.

## Scope

### In scope

- Knowledge reader and regression coverage for graph.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Show sources, exceptions and revision history in the rail.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Follow the five fixture stops and return to the same scroll position.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Follow the five fixture stops and return to the same scroll position.
- Run `npm run type-check && npm test` and include the relevant output.

## Context

Read the [specification](../specs/graph-visualization-design.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
