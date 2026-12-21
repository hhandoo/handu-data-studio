# ADR-0050: GitHub sign-in with the OAuth device flow

- **Status:** Accepted
- **Date:** 2026-12-21

## Context

Phase 8 asks for GitHub sign-in through the OAuth device flow, so people need not create and paste a personal access token. The product has no accounts and no app-hosted services. The network policy allows Git sync the person starts (ADR-0023), and nothing else for Git. The device flow needs an OAuth app registered on GitHub; its client id is public, but the repository owner must register it.

## Decision

1. **Signing in is a step of Git sync.** It is started only by the person, with **Sign In with GitHub** on a github.com remote in Source Control. Every request asks the network policy for `GitSync` first, so offline mode refuses it before anything is sent. It talks only to `https://github.com`:
   - `POST /login/device/code` with the client id and scope `repo`;
   - `POST /login/oauth/access_token` with the device code.

   There are no redirects, a 30 s timeout, and answers of at most 64 KiB.
2. **What GitHub returns is checked.**
   - The verification page must be an `https://github.com/` address with no user name; it is opened only through `openGithubPage`.
   - Codes and tokens have bounded lengths and printable characters only.
   - The token type must be `bearer`.
   - Unknown error codes are not echoed.
   - Tokens and device codes never appear in errors, logs or the UI. The device code stays in the Rust process.
3. **Polling follows GitHub.** The app polls at GitHub's interval and slows down when told to (`slow_down`). It stops at `access_denied`, `expired_token`, the code's expiry, a cancel, or when the dialog is closed.
4. **The token is stored like a pasted one** (ADR-0023): saved for host `github.com` in the system vault or the encrypted credential file, chosen as for a pasted token. It is then sent only to github.com when syncing. The audit log records "signed in to GitHub", without the token.
5. **The client id is set at build time** (`HDS_GITHUB_OAUTH_CLIENT_ID`), like the release source (`HDS_GITHUB_OWNER`). A build without one shows the button disabled, with "GitHub sign-in is not set up in this build; add a token instead". No client id is invented or committed.

## Consequences

- People can sign in without making a token by hand, and the token is kept where pasted ones are.
- Until the owner registers an OAuth app and sets its client id in the release build, released builds offer token entry only.
- The flow was tested against a local TLS stand-in that answers as GitHub's documentation describes (`scripts/github-device-flow-test-server.py`), not against github.com.
- Tokens from the device flow are user-to-server tokens, which GitHub may expire. When one is refused, the person signs in again (the existing "refused the token" message applies).

## Alternatives considered

- **Web flow with a loopback redirect:** this needs a client secret in the app, which must not ship.
- **A relay service holding the secret:** this is an app-hosted service, which the product rules exclude.
