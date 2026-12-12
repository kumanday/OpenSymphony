---
id: OSYM-937
title: Cross graph destinations
milestone: 'M4.7: Connected investigations'
priority: 3
estimate: 5
blockedBy:
- OSYM-936
- OSYM-911
blocks:
- OSYM-938
areas:
- ui-core
parent: null
---

## Summary

Connect tasks, claims, tests and symbols with revision-aware navigation.

## Scope

### In scope

- Cross graph destinations and regression coverage for ui-core.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Connect tasks, claims, tests and symbols with revision-aware navigation.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Trace from a completed task to a test and back.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Trace from a completed task to a test and back.
- Run `npm run type-check && npm test` and include the relevant output.

## Context

Read the [specification](../specs/llm-wiki-graph-view-spec.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
