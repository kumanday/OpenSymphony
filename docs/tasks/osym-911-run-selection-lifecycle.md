---
id: OSYM-911
title: Run selection lifecycle
milestone: 'M4.1: Runtime correctness'
priority: 2
estimate: 5
blockedBy:
- OSYM-910
blocks:
- OSYM-937
areas:
- ui-core
parent: null
---

## Summary

Clear selected run, inputs, approvals and diffs together when a run disappears.

## Scope

### In scope

- Run selection lifecycle and regression coverage for ui-core.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Clear selected run, inputs, approvals and diffs together when a run disappears.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Remove a running task and verify all previous actions are disabled.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Remove a running task and verify all previous actions are disabled.
- Run `npm run type-check && npm test` and include the relevant output.

## Context

Read the [specification](../specs/semantic-project-memory.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
