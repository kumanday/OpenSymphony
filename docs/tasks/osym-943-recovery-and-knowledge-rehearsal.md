---
id: OSYM-943
title: Recovery and knowledge rehearsal
milestone: 'M4.9: Release qualification'
priority: 2
estimate: 8
blockedBy:
- OSYM-922
- OSYM-927
- OSYM-942
blocks:
- OSYM-945
areas:
- migration
parent: null
---

## Summary

Rehearse conversion, recovery and held-out evaluation.

## Scope

### In scope

- Recovery and knowledge rehearsal and regression coverage for migration.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Rehearse conversion, recovery and held-out evaluation.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Check 20 dependency cases and 10 architecture questions against the semantic spec.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Check 20 dependency cases and 10 architecture questions against the semantic spec.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/ladybug-memory-architecture.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
