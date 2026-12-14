# ADR-0008: Local-first operation and a central network policy

- **Status:** Accepted
- **Date:** 2026-12-14

## Context

The product forbids accounts, telemetry and all network activity except DB connections, user DB operations, update checks and approved update downloads, and requires a genuine offline mode.

## Decision

All network-capable code calls `NetworkPolicy::check(NetworkPurpose)` first. Purposes are a closed enum. Offline mode blocks every application-initiated purpose; DB connections have their own switch. No dependency that phones home is allowed.

## Consequences

Adding a new kind of network traffic requires changing a closed enum, which is a visible, reviewable change. Tests assert that blocked purposes fail before any request is made.
