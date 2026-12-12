---
id: OSYM-944
title: Integrated graph qualification
milestone: 'M4.9: Release qualification'
priority: 2
estimate: 8
blockedBy:
- OSYM-939
- OSYM-940
- OSYM-942
blocks:
- OSYM-945
areas:
- desktop
parent: null
---

## Summary

Measure web and packaged journeys on both paint paths.

## Scope

### In scope

- Integrated graph qualification and regression coverage for desktop.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Measure web and packaged journeys on both paint paths.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Verify 500 ms interaction, 100 ms selection and 33 ms pan p95 budgets.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Verify 500 ms interaction, 100 ms selection and 33 ms pan p95 budgets.
- Run `npm run type-check && npm test` and include the relevant output.

## Context

Read the [specification](../specs/ladybug-memory-architecture.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
