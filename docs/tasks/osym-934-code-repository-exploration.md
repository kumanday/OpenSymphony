---
id: OSYM-934
title: Code repository exploration
milestone: 'M4.6: Knowledge and code experiences'
priority: 3
estimate: 5
blockedBy:
- OSYM-916
- OSYM-931
blocks:
- OSYM-935
areas:
- code-intelligence
parent: null
---

## Summary

Present repository, directory, file and symbol views with confidence and incoming links.

## Scope

### In scope

- Code repository exploration and regression coverage for code-intelligence.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Present repository, directory, file and symbol views with confidence and incoming links.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Open a symbol and distinguish missing coverage from an empty neighborhood.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Open a symbol and distinguish missing coverage from an empty neighborhood.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/graph-visualization-design.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
