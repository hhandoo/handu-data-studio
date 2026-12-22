#!/usr/bin/env python3
"""Third-party components of a release: SBOM, notices and licence policy.

    scripts/release/third_party.py sbom     OUT.cdx.json
    scripts/release/third_party.py notices  OUT.txt
    scripts/release/third_party.py check

The components are what ships. Rust crates are those reachable through
normal and build dependencies from the bridge library (`hds_bridge`) and the
background runtime (`hds-service`, binary `hds-runtime`), on any target. Dart
packages are those reachable from the app's non-dev dependencies. Fonts
bundled with the design system are added. Nothing is downloaded: the inputs
are `cargo metadata --locked --offline`, `flutter pub deps --json`, and the
licence files already in the local Cargo and pub caches.

`check` applies the licence policy: every component must have a licence
expression that the allow-list satisfies (an OR needs one allowed choice, an
AND needs all). A component without a known licence fails until it is
reviewed and listed in `licence-overrides.json` beside this script.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import uuid
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
APP = ROOT / "apps" / "desktop"
OVERRIDES = Path(__file__).with_name("licence-overrides.json")

# Licences a component may ship under. MPL-2.0 is file-level copyleft: the
# files are shipped unmodified, and the notice says where the source is.
ALLOWED = {
    "MIT", "MIT-0", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-1-Clause",
    "BSD-2-Clause", "BSD-3-Clause", "0BSD", "ISC", "Zlib", "Unicode-3.0",
    "Unicode-DFS-2016", "Unlicense", "CC0-1.0", "BSL-1.0", "CDLA-Permissive-2.0",
    "MPL-2.0", "OFL-1.1",
}
# A licence outside ALLOWED can be accepted for one reviewed component only, in
# that component's `accept` list in licence-overrides.json, never for all: a new
# dependency under it is refused until it is reviewed too. libgit2 is the case
# (GPL-2.0 with its linking exception, and LibXDiff under LGPL-2.1+).

RUST_ROOTS = ("hds_bridge", "hds-service")


@dataclass
class Component:
    ecosystem: str  # cargo | pub | font
    name: str
    version: str
    licence: str | None  # SPDX expression, or None when unknown
    licence_files: list[Path] = field(default_factory=list)
    source: str = ""
    accept: frozenset[str] = frozenset()  # extra licences reviewed for this component

    @property
    def purl(self) -> str:
        if self.ecosystem == "cargo":
            return f"pkg:cargo/{self.name}@{self.version}"
        if self.ecosystem == "pub":
            return f"pkg:pub/{self.name}@{self.version}"
        return f"pkg:generic/{self.name}@{self.version}"


# ---- licence expressions ---------------------------------------------------------------

def normalise(expr: str) -> str:
    """Old Cargo `A/B` means `A OR B`."""
    expr = re.sub(r"\s*/\s*", " OR ", expr.strip())
    return re.sub(r"\s+", " ", expr)


def _tokens(expr: str) -> list[str]:
    return re.findall(r"\(|\)|[A-Za-z0-9.+\-]+(?: WITH [A-Za-z0-9.+\-]+)?", expr)


def allowed(expr: str, allow: set[str] = ALLOWED) -> bool:
    """Whether `expr` (SPDX, OR binds looser than AND) can be met by `allow`."""
    toks = _tokens(normalise(expr))
    pos = 0

    def parse_or() -> bool:
        nonlocal pos
        ok = parse_and()
        while pos < len(toks) and toks[pos] == "OR":
            pos += 1
            ok = parse_and() or ok
        return ok

    def parse_and() -> bool:
        nonlocal pos
        ok = parse_atom()
        while pos < len(toks) and toks[pos] == "AND":
            pos += 1
            ok = parse_atom() and ok
        return ok

    def parse_atom() -> bool:
        nonlocal pos
        if pos >= len(toks):
            raise ValueError(f"licence expression ends early: {expr!r}")
        t = toks[pos]
        pos += 1
        if t == "(":
            ok = parse_or()
            if pos >= len(toks) or toks[pos] != ")":
                raise ValueError(f"unbalanced licence expression: {expr!r}")
            pos += 1
            return ok
        if t.endswith("+"):
            t = t[:-1]
        return t in allow

    result = parse_or()
    if pos != len(toks):
        raise ValueError(f"unexpected {toks[pos]!r} in licence expression {expr!r}")
    return result


def classify(text: str) -> str | None:
    """The SPDX id of a common licence text, or None."""
    t = re.sub(r"\s+", " ", text)
    if "Apache License" in t and "Version 2.0" in t:
        return "Apache-2.0"
    if "Mozilla Public License Version 2.0" in t or "Mozilla Public License, v. 2.0" in t:
        return "MPL-2.0"
    if "Permission is hereby granted, free of charge" in t:
        return "MIT"
    if "Redistribution and use in source and binary forms" in t:
        return "BSD-3-Clause" if ("Neither the name" in t or "neither the name" in t) else "BSD-2-Clause"
    if "Permission to use, copy, modify, and/or distribute this software" in t:
        return "ISC"
    if "SIL OPEN FONT LICENSE" in t.upper():
        return "OFL-1.1"
    return None


def licence_files(folder: Path) -> list[Path]:
    if not folder.is_dir():
        return []
    names = sorted(p for p in folder.iterdir() if p.is_file() and re.match(r"(?i)^(licen[cs]e|copying|notice)", p.name))
    return names


# ---- gathering -------------------------------------------------------------------------

def cargo_components() -> list[Component]:
    out = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--offline"],
        cwd=ROOT, check=True, capture_output=True, text=True,
    ).stdout
    meta = json.loads(out)
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    workspace = set(meta["workspace_members"])
    roots = [pid for pid in workspace if packages[pid]["name"] in RUST_ROOTS]
    if len(roots) != len(RUST_ROOTS):
        raise SystemExit(f"cargo metadata has no {RUST_ROOTS}")
    seen: set[str] = set()
    stack = list(roots)
    while stack:
        pid = stack.pop()
        if pid in seen:
            continue
        seen.add(pid)
        for dep in nodes[pid]["deps"]:
            if any(k["kind"] in (None, "build") for k in dep["dep_kinds"]):
                stack.append(dep["pkg"])
    comps = []
    for pid in sorted(seen - workspace, key=lambda i: (packages[i]["name"], packages[i]["version"])):
        p = packages[pid]
        folder = Path(p["manifest_path"]).parent
        lic = p.get("license")
        files = licence_files(folder)
        if p.get("license_file"):
            lf = folder / p["license_file"]
            if lf.is_file() and lf not in files:
                files.append(lf)
            if not lic and lf.is_file():
                lic = classify(lf.read_text(errors="replace"))
        comps.append(Component("cargo", p["name"], p["version"], normalise(lic) if lic else None, files, p.get("repository") or ""))
    return comps


def pub_components() -> list[Component]:
    flutter = os.environ.get("FLUTTER", "flutter")
    out = subprocess.run([flutter, "pub", "deps", "--json"], cwd=APP, check=True, capture_output=True, text=True).stdout
    deps = json.loads(out[out.find("{"):])
    by_name = {p["name"]: p for p in deps["packages"]}
    root = by_name[deps["root"]]
    seen: set[str] = set()
    stack = list(root["directDependencies"])
    while stack:
        name = stack.pop()
        if name in seen:
            continue
        seen.add(name)
        stack.extend(by_name[name]["dependencies"])
    pub_cache = Path(os.environ.get("PUB_CACHE", Path.home() / ".pub-cache"))
    flutter_root = Path(subprocess.run(["sh", "-c", f"dirname $(dirname $(readlink -f $(command -v {flutter})))"],
                                       capture_output=True, text=True).stdout.strip())
    comps = []
    for name in sorted(seen):
        p = by_name[name]
        src = p["source"]
        if src == "path":
            continue  # this repository's own packages (Apache-2.0)
        if src == "hosted":
            folder = pub_cache / "hosted" / "pub.dev" / f"{name}-{p['version']}"
        elif src == "sdk":
            folder = flutter_root / "packages" / name
            if name == "sky_engine":
                folder = flutter_root / "bin" / "cache" / "pkg" / "sky_engine"
        else:
            folder = Path("/nonexistent")
        files = licence_files(folder)
        if not files and src == "sdk":
            # SDK packages without their own file are under the Flutter
            # repository's licence.
            files = licence_files(flutter_root)[:1]
        lic = classify(files[0].read_text(errors="replace")) if files else None
        if src == "sdk" and name == "sky_engine":
            # The Flutter engine: many components, each with its notice in
            # this file (shown in the app's licence page too).
            lic = "BSD-3-Clause"
        comps.append(Component("pub", name, p["version"], lic, files, src))
    return comps


def font_components() -> list[Component]:
    fonts = ROOT / "packages" / "design_system" / "fonts"
    comps = []
    for name, version in (("Inter", "4"), ("JetBrains Mono", "2")):
        files = sorted(p for p in fonts.rglob("*") if p.is_file() and "OFL" in p.name.upper()
                       and name.split()[0].lower() in str(p).lower())
        comps.append(Component("font", name, version, "OFL-1.1", files, "bundled font"))
    return comps


def overrides() -> dict:
    return json.loads(OVERRIDES.read_text()) if OVERRIDES.is_file() else {}


def gather() -> list[Component]:
    comps = cargo_components() + pub_components() + font_components()
    reviewed = overrides()
    for c in comps:
        key = f"{c.ecosystem}:{c.name}"
        if key in reviewed:
            c.licence = reviewed[key]["licence"]
            c.accept = frozenset(reviewed[key].get("accept", ()))
    return comps


# ---- outputs ---------------------------------------------------------------------------

def app_version() -> str:
    text = (APP / "pubspec.yaml").read_text()
    m = re.search(r"^version:\s*([^\s+]+)", text, re.M)
    return m.group(1) if m else "0.0.0"


def sbom(comps: list[Component]) -> dict:
    version = app_version()
    epoch = os.environ.get("SOURCE_DATE_EPOCH")
    when = datetime.fromtimestamp(int(epoch), timezone.utc) if epoch else datetime.now(timezone.utc)
    return {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "serialNumber": f"urn:uuid:{uuid.uuid5(uuid.NAMESPACE_URL, f'handu-forge/{version}')}",
        "version": 1,
        "metadata": {
            "timestamp": when.strftime("%Y-%m-%dT%H:%M:%SZ"),
            "tools": {"components": [{"type": "application", "name": "third_party.py", "version": "1"}]},
            "component": {
                "type": "application",
                "bom-ref": "handu-forge",
                "name": "handuFORGE",
                "version": version,
                "licenses": [{"license": {"id": "Apache-2.0"}}],
            },
        },
        "components": [
            {
                "type": "library" if c.ecosystem != "font" else "file",
                "bom-ref": c.purl,
                "name": c.name,
                "version": c.version,
                "purl": c.purl,
                "licenses": [{"expression": c.licence}] if c.licence else [],
                "properties": [{"name": "hds:ecosystem", "value": c.ecosystem}],
            }
            for c in comps
        ],
    }


def notices(comps: list[Component]) -> str:
    out = [
        "handuFORGE: third-party notices",
        "",
        "This product includes the components below, each under its own licence.",
        "Licence texts follow each entry as they appear in the component's sources.",
        "Components under MPL-2.0 are shipped unmodified; their source is available",
        "from the location given with them.",
        "",
    ]
    texts: dict[str, str] = {}
    for c in comps:
        out.append("=" * 78)
        out.append(f"{c.name} {c.version} ({c.ecosystem})")
        out.append(f"Licence: {c.licence or 'unknown'}")
        if c.source and c.source.startswith("http"):
            out.append(f"Source: {c.source}")
        out.append("")
        for f in c.licence_files:
            text = f.read_text(errors="replace").strip()
            ref = texts.get(text)
            if ref:
                out.append(f"[{f.name}: same text as {ref}]")
            else:
                texts[text] = f"{c.name} {c.version}"
                out.append(text)
            out.append("")
        if not c.licence_files:
            out.append(f"[no licence file in the package; licence declared as {c.licence}; see the standard texts at the end]")
            out.append("")
    # The standard texts, for packages that declare a licence without a file.
    out.append("=" * 78)
    out.append("Standard licence texts")
    out.append("")
    for spdx in ("MIT", "Apache-2.0"):
        sample = next(
            (f for c in comps for f in c.licence_files if classify(f.read_text(errors="replace")) == spdx and spdx in (c.licence or "")),
            None,
        )
        if sample is not None:
            out.append(f"--- {spdx} ---")
            out.append(sample.read_text(errors="replace").strip())
            out.append("")
    return "\n".join(out) + "\n"


def check(comps: list[Component]) -> list[str]:
    bad = []
    for c in comps:
        if not c.licence:
            bad.append(f"{c.ecosystem}:{c.name} {c.version}: no known licence (review it and add it to {OVERRIDES.name})")
            continue
        try:
            ok = allowed(c.licence, ALLOWED | c.accept)
        except ValueError as e:
            bad.append(f"{c.ecosystem}:{c.name} {c.version}: {e}")
            continue
        if not ok:
            bad.append(f"{c.ecosystem}:{c.name} {c.version}: {c.licence} is not allowed")
    return bad


def main(argv: list[str]) -> int:
    if not argv or argv[0] not in ("sbom", "notices", "check"):
        print(__doc__, file=sys.stderr)
        return 2
    comps = gather()
    if argv[0] == "check":
        bad = check(comps)
        for b in bad:
            print(b, file=sys.stderr)
        counts = {}
        for c in comps:
            counts[c.ecosystem] = counts.get(c.ecosystem, 0) + 1
        print(f"{len(comps)} components ({', '.join(f'{v} {k}' for k, v in sorted(counts.items()))}); "
              f"{len(bad)} outside the licence policy")
        return 1 if bad else 0
    if len(argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    target = Path(argv[1])
    target.parent.mkdir(parents=True, exist_ok=True)
    if argv[0] == "sbom":
        target.write_text(json.dumps(sbom(comps), indent=2) + "\n")
    else:
        target.write_text(notices(comps))
    print(f"wrote {target} ({len(comps)} components)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
