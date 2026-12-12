---
id: OSYM-922
title: Seed review controls
milestone: 'M4.3: Migration and project seeding'
priority: 2
estimate: 8
blockedBy:
- OSYM-921
- OSYM-925
blocks:
- OSYM-943
areas:
- desktop
parent: null
---

## Summary

Offer preview, pause, resume, cancellation and evidence review through CLI and desktop.

## Scope

### In scope

- Seed review controls and regression coverage for desktop.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Offer preview, pause, resume, cancellation and evidence review through CLI and desktop.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Stop a partially processed job and verify accepted claims and cost receipts survive.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Stop a partially processed job and verify accepted claims and cost receipts survive.
- Run `npm run type-check && npm test` and include the relevant output.

## Context

Read the [specification](../specs/ladybug-memory-architecture.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
