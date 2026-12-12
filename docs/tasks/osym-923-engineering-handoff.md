---
id: OSYM-923
title: Engineering handoff
milestone: 'M4.4: Semantic engineering memory'
priority: 2
estimate: 5
blockedBy:
- OSYM-914
blocks:
- OSYM-924
areas:
- memory
parent: null
---

## Summary

Extract structured lessons before workpad truncation.

## Scope

### In scope

- Engineering handoff and regression coverage for memory.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Extract structured lessons before workpad truncation.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Capture a warning after a 450-word plan and confirm it survives in the brief.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Capture a warning after a 450-word plan and confirm it survives in the brief.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/semantic-project-memory.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
