---
id: OSYM-932
title: Knowledge atlas
milestone: 'M4.6: Knowledge and code experiences'
priority: 3
estimate: 5
blockedBy:
- OSYM-927
- OSYM-931
blocks:
- OSYM-933
areas:
- graph
parent: null
---

## Summary

Build named clusters, scoped counts and evidence filters.

## Scope

### In scope

- Knowledge atlas and regression coverage for graph.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Build named clusters, scoped counts and evidence filters.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Expand a multi-area topic and verify every visible count against search results.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Expand a multi-area topic and verify every visible count against search results.
- Run `npm run type-check && npm test` and include the relevant output.

## Context

Read the [specification](../specs/graph-visualization-design.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
