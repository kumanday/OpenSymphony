---
id: OSYM-917
title: Graph consumer cutover
milestone: 'M4.2: Native graph storage'
priority: 2
estimate: 8
blockedBy:
- OSYM-915
- OSYM-916
blocks:
- OSYM-919
areas:
- gateway
parent: null
---

## Summary

Route the CLI, gateway, MCP, archive and exports to the same graph writer and read model.

## Scope

### In scope

- Graph consumer cutover and regression coverage for gateway.

### Out of scope

- Live tracker writes, paid processing and production activation.

## Deliverables

- Route the CLI, gateway, MCP, archive and exports to the same graph writer and read model.
- Include a reproducible test and document the observable result.

## Acceptance Criteria

- [ ] Compare authorized results and reject mismatched owners across all transports.
- [ ] Preserve access boundaries and report unavailable evidence explicitly.

## Test Plan

- Compare authorized results and reject mismatched owners across all transports.
- Run `cargo test` and include the relevant output.

## Context

Read the [specification](../specs/ladybug-memory-architecture.md) and [4.0 roadmap](../implementation-plan.md#graph-native-intelligence).
Use the [milestone index](milestones.md) to locate the prerequisite work.

## Definition of Ready

- [ ] Verify prerequisite contracts and test fixtures on the integration branch.
- [ ] Confirm the scope above against the specification.

## Notes

Use the shared fixtures for graph work. Keep the scheduler independent of memory and rendering.
