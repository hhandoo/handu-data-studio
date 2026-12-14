# ADR-0007: GitHub Releases updater with signed checksum manifests

- **Status:** Accepted
- **Date:** 2026-12-14

## Context

The only distribution channel is GitHub Releases. Updates must be verified before execution, with no private keys or tokens in the app.

## Decision

Releases carry `SHA256SUMS` signed with Ed25519 (`ed25519-dalek` 3, `verify_strict`). The app embeds only the public key (build-time env). Downloads are HTTPS-only from GitHub hosts via `ureq` 3 with rustls and the OS certificate verifier. A `VerifiedArtifact` type can only be produced by verification and is re-verified before install. Platform installers handle replacement; the app never escalates privileges or installs silently.

## Consequences

Key rotation requires a release signed by the old key that ships the new public key. Builds without a configured key can check for updates but cannot download them. Unauthenticated API calls are subject to GitHub rate limits (60/h/IP), mitigated by a 24 h default interval.
