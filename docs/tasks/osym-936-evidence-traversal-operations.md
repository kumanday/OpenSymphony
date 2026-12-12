---
id: OSYM-936
title: Evidence traversal operations
milestone: 'M4.7: Connected investigations'
priority: 3
estimate: 5
blockedBy:
- OSYM-933
- OSYM-935
blocks:
- OSYM-937
areas:
- gateway
parent: null
---

## Summary

Return authorized bounded paths, predicates, evidence and destinations.

## Scope

### In scope

- Evidence traversal operations and regression coverage for gateway.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Return authorized bounded paths, predicates, evidence and destinations.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Insert a hidden shortcut and verify visible paths and counts stay unchanged.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Insert a hidden shortcut and verify visible paths and counts stay unchanged.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/llm-wiki-graph-view-spec.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
