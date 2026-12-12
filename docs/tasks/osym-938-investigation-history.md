---
id: OSYM-938
title: Investigation history
milestone: 'M4.7: Connected investigations'
priority: 3
estimate: 5
blockedBy:
- OSYM-937
blocks:
- OSYM-939
- OSYM-940
- OSYM-941
areas:
- ui-core
parent: null
---

## Summary

Restore filters, dates, camera, focus and reader position.

## Scope

### In scope

- Investigation history and regression coverage for ui-core.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Restore filters, dates, camera, focus and reader position.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Exercise Back and Forward after switching surfaces and reject revoked destinations.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Exercise Back and Forward after switching surfaces and reject revoked destinations.
- Run `npm run type-check && npm test` and include the relevant output.

## Context

Read the [specification](../specs/llm-wiki-graph-view-spec.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
