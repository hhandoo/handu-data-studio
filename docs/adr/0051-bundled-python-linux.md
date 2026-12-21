# ADR-0051: Linux packages carry the app's own Python

- **Status:** Accepted
- **Date:** 2026-12-21

## Context

D7 plans a `python-build-standalone` CPython 3.12 per target, with a read-only base environment built at packaging time from a pinned, hashed lock. ADR-0025 left this to Phase 10: until now, people had to install a Python with `ipykernel` and choose it. The app already looks for a `python` folder next to its executable (`python::bundled_candidate`) and never searches the system. The product rules forbid downloading dependencies at runtime.

## Decision

1. **Downloaded at packaging time only.** `scripts/package/bundle_python.sh <bundle> linux-x64` does the following:
   - downloads the runtime named in `scripts/package/python-runtime.lock`: python-build-standalone release `20261215`, CPython 3.12.16, `install_only_stripped`;
   - refuses it unless its SHA-256 matches;
   - installs `scripts/package/python-requirements-linux-x64.txt` with `pip --require-hashes --only-binary :all: --no-deps`. That file lists ipykernel, pandas, pyarrow and every dependency, each pinned by version and wheel SHA-256.

   The app itself downloads nothing.
2. **Where it goes.** The runtime goes into `<bundle>/python`, which the AppImage and the `.deb` both carry next to the executable. The app's existing lookup then finds it, so no app code changes beyond a comment. A Python the person chooses still takes precedence, as before.
3. **Read-only and precompiled.** Bytecode is compiled at packaging time with `--invalidation-mode unchecked-hash`. The interpreter therefore writes nothing into the install folder: AppImages are read-only, and copying changes timestamps. Project environments are still created in the user's data folder with `venv` and offline `pip`.
4. **Licences.** `python/THIRD_PARTY_PYTHON.txt` lists the runtime and each package with its licence. `THIRD_PARTY_NOTICES.txt` points to it.
5. **Opt-out for packagers:** `HDS_BUNDLE_PYTHON=0 scripts/package/linux.sh …` leaves it out.
6. **Linux x86_64 only for now.** Windows and macOS installers do not carry it yet: the same lock would need their wheels and a run on those systems, and neither has been done.

## Consequences

- On Linux, notebooks, Python activities and Python quality rules work out of the box, with ipykernel, pandas and pyarrow.
- Packages grow by about 106 MB compressed (535 MB installed). The packaging step needs github.com and PyPI.
- Updating the runtime or a package means editing the pins. `docs/development/bundled-python.md` gives the steps.
- `uv` is still not bundled; environments keep using venv and offline pip (ADR-0025's deviation stands).
- The CycloneDX SBOM still lists only Rust and Dart components. The bundled Python components are listed in `THIRD_PARTY_PYTHON.txt` instead.

## Alternatives considered

- **Downloading Python on first use:** this is a runtime download, which is forbidden.
- **Relying on a system Python:** this is the status quo, and it fails for people without one.
- **Conda:** larger, with licensing questions (D7).
