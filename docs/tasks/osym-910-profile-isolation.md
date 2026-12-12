---
id: OSYM-910
title: Profile isolation
milestone: 'M4.1: Runtime correctness'
priority: 2
estimate: 5
blockedBy: []
blocks:
- OSYM-911
areas:
- ui-core
parent: null
---

## Summary

Fence all pending reads, layout jobs and finalizers by profile generation.

## Scope

### In scope

- Profile isolation and regression coverage for ui-core.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Fence all pending reads, layout jobs and finalizers by profile generation.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Release the original request after switching profiles twice and verify no old content appears.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Release the original request after switching profiles twice and verify no old content appears.
- Run `npm run type-check && npm test` and include the relevant output.

## Context

Read the [specification](../specs/semantic-project-memory.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
