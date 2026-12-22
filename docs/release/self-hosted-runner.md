# Running CI and releases on a self-hosted runner

The workflows (ADR-0056) run on GitHub's `ubuntu-24.04` runner by default. To use your own Linux machine instead, register it as a runner and point the workflows at it with one repository variable. Nothing in the workflow files needs to change.

## Security first

The repository is public. A self-hosted runner executes the code of every workflow run sent to it, with the permissions of the user it runs as.

- CI does not run for pull requests from forks (the `rust` job's `if:`), so only branches of this repository reach the runner. Keep that condition.
- In Settings → Actions → General, set "Fork pull request workflows from outside collaborators" to require approval for all outside collaborators.
- Run the runner as a dedicated, unprivileged user, on a machine (or VM) that holds no other secrets. Do not run it as root.
- The release `publish` job, which receives the update-signing key, always runs on GitHub's runner, never on yours.

## Machine requirements

- Ubuntu 24.04 x64 (the system package names in `scripts/ci/linux-deps.sh` are Ubuntu's). 8 GB of RAM or more, and about 40 GB of free disk for the Rust and Flutter build folders, caches and packages.
- **Docker**, usable by the runner's user (member of the `docker` group): the connector tests start PostgreSQL, MySQL and MariaDB in containers.
- **System packages**: install them once as an administrator, so the runner needs no `sudo`:

  ```bash
  sudo apt-get install -y pkg-config libsecret-1-dev libdbus-1-dev openssl clang cmake ninja-build libgtk-3-dev libx11-dev libxi-dev liblzma-dev libstdc++-12-dev xvfb dpkg-dev curl xz-utils
  ```

  Each job runs `scripts/ci/linux-deps.sh`, which only checks when everything is there. If something is missing it installs it with passwordless `sudo` when available, and otherwise fails with the list of missing packages.
- **Python 3** (`python3`, present on Ubuntu) for the licence tool.
- Rust and Flutter are installed by the workflow (pinned versions), into the runner's tool cache.

## Setup

1. Settings → Actions → Runners → New self-hosted runner: follow GitHub's steps on the machine, as the dedicated user. Give it a label, for example `handuforge`. Install it as a service (`./svc.sh install`) so it starts with the machine.
2. Settings → Secrets and variables → Actions → Variables:
   - `HDS_LINUX_RUNNER` = `["self-hosted","linux","x64","handuforge"]` (JSON list of the runner's labels). Remove the variable to go back to GitHub's runner.
   - `HDS_DOWNLOAD_CACHE` = a folder on the runner, for example `/home/runner-user/hds-download-cache`. Verified downloads (Python, JRE, Spark, appimagetool, the AppImage runtime: about 600 MB) are kept there and reused; each is checked against its pinned checksum before use. Optional.
3. Recommended: Settings → Branches → a rule for `main` that requires a pull request and the status checks "Rust" and "App" to pass, with "Require branches to be up to date before merging".

## What runs where

| Workflow | Job | Runner |
| --- | --- | --- |
| CI (pull request `dev` → `main`) | Rust, App | `HDS_LINUX_RUNNER` |
| Release (push to `main`) | prepare, package | `HDS_LINUX_RUNNER` |
| Release | publish (signing key) | GitHub `ubuntu-24.04` |

One runner is enough: the jobs run one after another.

## Housekeeping

- `actions/checkout` cleans the work folder at the start of each job (`git clean -ffdx`), so build folders such as `target/` and `apps/desktop/build/` do not carry over between runs. Compiled Rust dependencies are restored by the Rust cache action from GitHub's cache; the Flutter SDK and pub packages by the Flutter action's cache; large downloads by `HDS_DOWNLOAD_CACHE`.
- Containers are removed after each run (`hds-ci-pg` explicitly, the service containers by the runner).
