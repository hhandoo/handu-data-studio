# Privacy

handuFORGE is a desktop program that runs on your computer. It has no accounts, no sign-up, no telemetry, no analytics, no crash reporting and no usage tracking. Handu Corporation receives nothing from the app.

This page describes what the app stores and what it sends. The rules are enforced in code by one network gate (`docs/architecture/network-policy.md`) and checked by a test that records every connection the app makes (Scenario G).

## What stays on your computer

| What | Where | Notes |
| --- | --- | --- |
| Settings, saved connection profiles, run history, the audit log, warehouses | The app's data folder (shown in Settings) | Connection profiles hold host, port, database and user name, never passwords. |
| Database passwords and Git tokens | The system's credential vault (Keychain, Windows Credential Manager, Secret Service), or the app's encrypted credential file if there is no vault | Never written as plain text. Never put in logs, projects or exports unless you seal an export with a passphrase. |
| Projects | Folders you choose | Project files hold no passwords. |
| Logs | `logs/` in the data folder | They hold no SQL text, passwords, tokens or connection settings. Kept for 14 days. |

Uninstalling the app leaves this data in place. INSTALLATION.md says how to remove it.

## What the app sends, and when

The app makes a network connection only:

1. to a database server you configured, when you connect to it or run something on it;
2. to GitHub's release API, to check for an update (at start-up and on the schedule you choose; you can turn this off);
3. to GitHub's release file servers, to download an update after you approve it;
4. to a Git remote over HTTPS, when you start a clone, fetch, pull or push, including signing in to GitHub for it.

**Offline mode** (Settings, or the network chip in the title bar) blocks items 2 to 4. Database connections have their own switch, so offline mode never cuts a session you opened.

An update check tells GitHub your IP address and that a program asked for the latest release, as any request to a web server does. GitHub's own privacy statement covers what GitHub does with it. The request names the app and its version (`handu-forge-updater/<version>`) and carries no identifier of you or of your installation.

## Your code and data

- Code in notebooks and Python script activities runs as you, with your permissions. In offline mode, or with **Block network access for Python**, the app stops it from opening network connections on Linux 6.7 or later; elsewhere such a kernel is not started.
- Nothing you open, query or write is uploaded anywhere by the app.
- Bug reports are opened by you, on GitHub, with what you choose to include. The app never sends one.

## Contact

Report privacy or security problems as SECURITY.md describes.
