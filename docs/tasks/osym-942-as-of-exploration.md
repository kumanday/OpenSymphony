---
id: OSYM-942
title: As of exploration
milestone: 'M4.8: Operational intelligence'
priority: 3
estimate: 8
blockedBy:
- OSYM-941
- OSYM-940
blocks:
- OSYM-943
- OSYM-944
areas:
- graph
parent: null
---

## Summary

Distinguish observation and effective times across knowledge, code and tasks.

## Scope

### In scope

- As of exploration and regression coverage for graph.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Distinguish observation and effective times across knowledge, code and tasks.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Recapture an old PR and verify the finding never precedes its observation time.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Recapture an old PR and verify the finding never precedes its observation time.
- Run `npm run type-check && npm test` and include the relevant output.

## Context

Read the [specification](../specs/graph-visualization-engine.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
