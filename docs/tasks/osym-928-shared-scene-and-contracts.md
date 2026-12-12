---
id: OSYM-928
title: Shared scene and contracts
milestone: 'M4.5: Shared canvas engine'
priority: 3
estimate: 5
blockedBy:
- OSYM-914
blocks:
- OSYM-929
areas:
- graph
parent: null
---

## Summary

Define scope, revisions, groups, typed links and coverage.

## Scope

### In scope

- Shared scene and contracts and regression coverage for graph.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Define scope, revisions, groups, typed links and coverage.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Round-trip identities across fixture, HTTP and Tauri records.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Round-trip identities across fixture, HTTP and Tauri records.
- Run `npm run type-check && npm test` and include the relevant output.

## Context

Read the [specification](../specs/graph-visualization-engine.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
