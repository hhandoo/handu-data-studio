# ADR-0009: OS credential vaults for secrets

- **Status:** Accepted (amended by ADR-0012)
- **Date:** 2026-12-14

## Context

Database passwords must never be stored or exported as plaintext.

## Decision

Store secrets in the OS vault through `keyring` 4 (Keychain, Windows Credential Manager, Secret Service). Projects hold only opaque `CredentialRef`s. When no vault is available the app offers session-only (in-memory) storage. An encrypted-file fallback requires a separate ADR.

## Consequences

Exported projects are portable but secrets are not; users re-enter them on another machine. Headless Linux without Secret Service cannot persist secrets.
