---
id: OSYM-914
title: Typed graph schema
milestone: 'M4.2: Native graph storage'
priority: 2
estimate: 5
blockedBy:
- OSYM-913
blocks:
- OSYM-915
- OSYM-918
- OSYM-923
- OSYM-928
areas:
- memory
parent: null
---

## Summary

Define stable identities, source ownership, provenance and revision validity.

## Scope

### In scope

- Typed graph schema and regression coverage for memory.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Define stable identities, source ownership, provenance and revision validity.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Insert two calls with different locations and retry ingestion without duplicating either.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Insert two calls with different locations and retry ingestion without duplicating either.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/ladybug-memory-architecture.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
