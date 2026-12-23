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

import hashlib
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
# Licence texts of vendored code whose sources point at a file they do not carry,
# taken from the upstream project (see ADDED_TEXTS).
TEXTS_DIR = Path(__file__).with_name("licence-texts")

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
    vendored: list["Vendored"] = field(default_factory=list)  # C/C++ code carried inside a crate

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
    if "Boost Software License - Version 1.0" in t:
        return "BSL-1.0"
    if "Permission is hereby granted, free of charge" in t:
        return "MIT"
    if "Redistribution and use in source and binary forms" in t:
        return "BSD-3-Clause" if ("Neither the name" in t or "neither the name" in t) else "BSD-2-Clause"
    if "Permission to use, copy, modify, and/or distribute this software" in t:
        return "ISC"
    if "SIL OPEN FONT LICENSE" in t.upper():
        return "OFL-1.1"

    return None


LICENCE_NAME = re.compile(r"(?i)^(licen[cs]e|copying|notice|unlicense)")


def licence_files(folder: Path) -> list[Path]:
    if not folder.is_dir():
        return []
    names = sorted(p for p in folder.iterdir() if p.is_file() and LICENCE_NAME.match(p.name))
    return names


# ---- code vendored inside crates -------------------------------------------------------
#
# Some crates carry C/C++ libraries that are compiled into the product: libgit2 in
# libgit2-sys, zlib in libz-sys, BoringSSL/fiat code in ring, AWS-LC in aws-lc-sys,
# SQLite in libsqlite3-sys, and DuckDB with its third-party code inside
# libduckdb-sys's `duckdb.tar.gz`. Their licence texts are not the crate's
# top-level files, so they are gathered here from the crate's own sources: every
# licence file below the crate's top folder, the licence files inside a source
# archive, and, for a vendored library that has no licence file at all, the
# licence comment at the head of its source files (that comment is the only
# licence statement those sources carry).

ARCHIVE_SUFFIXES = (".tar.gz", ".tgz", ".tar.xz", ".tar.bz2", ".tar")
SOURCE_SUFFIXES = (".c", ".cc", ".cpp", ".cxx", ".h", ".hh", ".hpp", ".hxx", ".inc", ".ipp")
# Folders whose sub-folders are each one vendored library.
THIRD_PARTY_DIRS = ("third_party", "third-party", "deps", "vendor")
# Vendored sources that carry their licence only in a source comment, by crate.
LICENCE_SOURCES = {"libsqlite3-sys": ("sqlite3/sqlite3.c",)}
# A comment with one of these is a licence grant in itself, not a pointer to a file.
GRANT = re.compile(
    r"(?i)permission is hereby granted|redistribution and use in source and binary forms"
    r"|licensed under the apache license|under the apache license, version 2\.0"
    r"|permission is granted to anyone to use this software|disclaims copyright to this source code"
    r"|permission to use, copy, modify, and/or distribute|free and unencumbered software released into the public domain"
)
# Licences whose standard text (no copyright holder in it) is in the notices'
# appendix, so a source comment that names one of them, with its copyright line,
# gives the whole notice.
STANDARD_TEXTS = ("MIT", "Apache-2.0", "BSL-1.0")
NAMES_STANDARD = re.compile(
    r"(?i)SPDX-License-Identifier:[^\n]*\b(MIT|Apache-2\.0|BSL-1\.0)\b|\bMIT licen[cs]e\b|\bApache License,? Version 2\.0\b"
    r"|Boost Software License,? Version 1\.0"
)
# Vendored code whose sources name a licence file that the crate does not
# carry, reviewed one by one (licence review L5). An entry is either "Covered:"
# (the text is in the notices by another route, said how) or "Open:" (the text
# is still to be added). A gap that is in neither list fails `check`.
REVIEWED_TEXT_GAPS: dict[str, str] = {
    "libgit2-sys:libgit2/deps/xdiff": (
        "Covered: LibXDiff's files name the GNU LGPL 2.1, whose full text is at the end of"
        " libgit2/COPYING (above); xhistogram.c carries its Eclipse Distribution Licence in full."
    ),
}


@dataclass(frozen=True)
class AddedText:
    """A licence text from a vendored library's upstream project, kept in TEXTS_DIR."""

    file: str  # name in TEXTS_DIR
    source: str  # where it was taken from, at a fixed tag
    sha256: str  # of the file as reviewed; a changed file is refused


# Upstream licence texts for vendored code whose sources only point at a file
# that the crate does not carry (licence review L5). DuckDB's source archive
# keeps RE2's and Zstandard's sources but not their LICENSE files; its Parquet
# code is generated by the Thrift compiler from Apache Parquet Format's
# parquet.thrift (Apache-2.0, whose full text is in the notices' appendix) and
# carries no statement at all, so that file's licence header and the project's
# NOTICE are added.
ADDED_TEXTS: dict[str, tuple[AddedText, ...]] = {
    "libduckdb-sys:duckdb.tar.gz:duckdb/third_party/re2": (
        AddedText(
            "re2-LICENSE",
            "https://github.com/google/re2/blob/2024-07-02/LICENSE",
            "6040cda75d90b1738292a631d89934c411ef7ffd543c4d6a1b7edfc8edf29449",
        ),
    ),
    "libduckdb-sys:duckdb.tar.gz:duckdb/third_party/zstd": (
        # DuckDB bundles Zstandard 1.5.6 (zstd.h); it is offered under BSD-3-Clause
        # or GPL-2.0, and is used here under the BSD licence.
        AddedText(
            "zstd-LICENSE",
            "https://github.com/facebook/zstd/blob/v1.5.6/LICENSE",
            "7055266497633c9025b777c78eb7235af13922117480ed5c674677adc381c9d8",
        ),
    ),
    "libduckdb-sys:duckdb.tar.gz:duckdb/third_party/parquet": (
        AddedText(
            "parquet-thrift-licence-header.txt",
            "https://github.com/apache/parquet-format/blob/apache-parquet-format-2.10.0/src/main/thrift/parquet.thrift",
            "4d3ff7949b3701af698e3d385874f4987042b9514b19243800ff6c1691b45d3a",
        ),
        AddedText(
            "parquet-format-NOTICE",
            "https://github.com/apache/parquet-format/blob/apache-parquet-format-2.10.0/NOTICE",
            "28768ced5daf23a48a7fa7da0a16846c8c254e0a065cf29d5b17ef7fbad2e5fd",
        ),
    ),
}


# What the notices say about an added text, where the text alone does not say it.
ADDED_NOTES: dict[str, str] = {
    "libduckdb-sys:duckdb.tar.gz:duckdb/third_party/parquet": (
        "parquet_types.h and parquet_types.cpp are generated by the Apache Thrift compiler from"
        " parquet.thrift of Apache Parquet Format, licensed under the Apache License, Version 2.0"
        " (full text in the standard texts at the end). Its licence header and NOTICE follow."
    ),
    "libduckdb-sys:duckdb.tar.gz:duckdb/third_party/zstd": (
        "Zstandard is offered under the BSD licence below or the GPLv2; it is used here under the BSD licence."
    ),
}


def sha256_of(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


@dataclass
class Vendored:
    """A library vendored inside a crate, with the licence texts found for it."""

    crate: str
    version: str
    path: str  # where it is in the crate, e.g. libgit2 or duckdb.tar.gz:duckdb/third_party/zstd
    texts: list[tuple[str, str]] = field(default_factory=list)  # (origin, text)
    complete: bool = True  # False: the sources point at a licence text the crate does not carry
    error: str | None = None  # the sources could not be read (an archive that does not open)
    note: str | None = None  # about an added upstream text (ADDED_NOTES)

    @property
    def key(self) -> str:
        return f"{self.crate}:{self.path}"


def licence_comments_in(text: str) -> list[str]:
    """The comments in a source file's head that state a licence (not a copyright line alone)."""
    out = []
    for m in re.finditer(r"/\*.*?\*/|(?:[ \t]*//[^\n]*\n)+", text[:HEAD_BYTES], re.S):
        comment = m.group(0).strip()
        if licence_kind(comment):
            out.append(comment)
    return out


def leading_licence_comment(text: str) -> str | None:
    """The first comment in a source file's head that states a licence."""
    found = licence_comments_in(text)
    return found[0] if found else None


def _flat(comment: str) -> str:
    """A comment's words on one line, without comment markers, for the phrase checks."""
    return re.sub(r"[\s/*#!=-]*\n[\s/*#!=]*|\s+", " ", comment)


# The phrases that tell which licence a comment states; two comments with the same
# set state the same licence and differ only in their copyright lines.
LICENCE_KIND = re.compile(
    r"(?i)permission is hereby granted|redistribution and use in source and binary forms|apache license"
    r"|bsd[- ]style licen[cs]e|bsd 2-clause|gplv2|gnu (?:lesser )?general public licen[cs]e|boost software licen[cs]e"
    r"|\bmit licen[cs]e|spdx-license-identifier:[^\n*]*|public domain|disclaims copyright"
    r"|permission is granted to anyone to use this software|permission to use, copy, modify, and/or distribute"
    r"|eclipse distribution licen[cs]e"
)


def licence_kind(comment: str) -> frozenset[str]:
    return frozenset(k.lower().strip() for k in LICENCE_KIND.findall(_flat(comment)))


def comment_is_complete(comment: str) -> bool:
    """Whether a licence comment is the whole notice: a grant in full, or a copyright
    line with a licence whose standard text is in the notices' appendix."""
    flat = _flat(comment)
    return bool(GRANT.search(flat) or NAMES_STANDARD.search(flat))


def licence_comments(sources: list[tuple[str, str]]) -> tuple[list[tuple[str, str]], bool]:
    """The licence comments of one library's (origin, text) sources, one per licence
    stated (the most complete, then the longest, of each), and whether they are
    complete: every comment that only points at a licence text (`see the LICENSE
    file`) must be matched by a full text of the same licence among them."""
    best: dict[frozenset, tuple[tuple[int, int], str, str]] = {}
    for origin, text in sources:
        for comment in licence_comments_in(text):
            kind = licence_kind(comment)
            rank = (1 if comment_is_complete(comment) else 0, len(comment))
            if kind not in best or rank > best[kind][0]:
                best[kind] = (rank, origin, comment)
    full = [kind for kind, (rank, _, _) in best.items() if rank[0]]
    complete = bool(best) and all(rank[0] or any(kind <= f for f in full) for kind, (rank, _, _) in best.items())
    chosen = sorted(best.values(), key=lambda b: b[1])
    return [(origin, comment) for _, origin, comment in chosen], complete


def _library_of(rel: str) -> str | None:
    """The vendored library folder a relative path is in (`x/third_party/lib/...` ->
    `x/third_party/lib`), or None."""
    parts = rel.split("/")
    for i, part in enumerate(parts[:-2]):
        if part in THIRD_PARTY_DIRS:
            return "/".join(parts[: i + 2])
    return None


def _vendored_from_files(crate: str, version: str, label: str, files: dict[str, callable]) -> list[Vendored]:
    """Vendored libraries in one tree of files ({relative path: reader}). `label` prefixes
    each path (an archive's name, or empty for the crate folder)."""
    out: dict[str, Vendored] = {}
    prefix = f"{label}:" if label else ""
    licence_dirs = set()
    for rel in sorted(files):
        name = rel.rsplit("/", 1)[-1]
        if not LICENCE_NAME.match(name):
            continue
        folder = rel.rsplit("/", 1)[0] if "/" in rel else ""
        if not folder and not label:
            continue  # the crate's own top-level files are the component's licence files
        licence_dirs.add(folder)
        v = out.setdefault(folder, Vendored(crate, version, prefix + (folder or ".")))
        v.texts.append((prefix + rel, files[rel]()))
    # Libraries without any licence file: their sources' licence comment.
    libraries: dict[str, list[str]] = {}
    for rel in files:
        lib = _library_of(rel)
        if lib and rel.endswith(SOURCE_SUFFIXES):
            libraries.setdefault(lib, []).append(rel)
    for lib, sources in sorted(libraries.items()):
        if any(d == lib or d.startswith(lib + "/") for d in licence_dirs):
            continue
        found, complete = licence_comments([(prefix + rel, files[rel]()) for rel in sorted(sources)])
        v = Vendored(crate, version, prefix + lib, complete=complete)
        for origin, comment in found:
            v.texts.append((origin + " (licence comment)", comment))
        out[lib] = v
    return [out[k] for k in sorted(out)]


HEAD_BYTES = 65536


def _head(path: Path) -> bytes:
    with path.open("rb") as f:
        return f.read(HEAD_BYTES)


def _reader(read) -> callable:
    return lambda: read().decode("utf-8", errors="replace")


def vendored_code(crate: str, version: str, folder: Path) -> list[Vendored]:
    """Libraries vendored inside a crate's sources, with their licence texts."""
    if not folder.is_dir():
        return []
    import tarfile

    files: dict[str, callable] = {}
    archives = []
    for dirpath, dirnames, filenames in os.walk(folder):
        dirnames[:] = sorted(d for d in dirnames if not d.startswith(".") and d != "target")
        for f in filenames:
            p = Path(dirpath) / f
            rel = p.relative_to(folder).as_posix()
            if f.endswith(ARCHIVE_SUFFIXES):
                archives.append(p)
            elif LICENCE_NAME.match(f):
                files[rel] = _reader(p.read_bytes)
            elif rel.endswith(SOURCE_SUFFIXES):
                files[rel] = _reader(lambda p=p: _head(p))
    found = _vendored_from_files(crate, version, "", files)
    for rel in LICENCE_SOURCES.get(crate, ()):
        p = folder / rel
        if p.is_file():
            comments, complete = licence_comments([(rel, _head(p).decode("utf-8", errors="replace"))])
            v = Vendored(crate, version, rel.rsplit("/", 1)[0], complete=complete)
            v.texts.extend((f"{origin} (licence comment)", comment) for origin, comment in comments)
            found.append(v)
    for archive in sorted(archives):
        rel = archive.relative_to(folder).as_posix()
        members: dict[str, callable] = {}
        try:
            with tarfile.open(archive) as tar:
                for m in tar.getmembers():
                    name = m.name.rsplit("/", 1)[-1]
                    if m.isfile() and (LICENCE_NAME.match(name) or m.name.endswith(SOURCE_SUFFIXES)):
                        data = tar.extractfile(m)
                        if data is not None:
                            # Sources: only the head, where a licence comment is.
                            content = data.read() if LICENCE_NAME.match(name) else data.read(HEAD_BYTES)
                            members[m.name] = _reader(lambda d=content: d)
        except (tarfile.TarError, OSError, EOFError, ValueError) as e:
            # Not an archive after all (a test fixture, say), or a damaged one: what
            # it holds is unknown, so `check` reports it for review.
            found.append(Vendored(crate, version, rel, complete=False, error=f"could not be read as an archive ({e})"))
            continue
        found.extend(_vendored_from_files(crate, version, rel, members))
    return found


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
        comps.append(
            Component(
                "cargo", p["name"], p["version"], normalise(lic) if lic else None, files, p.get("repository") or "",
                vendored=vendored_code(p["name"], p["version"], folder),
            )
        )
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


def apply_added_texts(comps: list[Component], added: dict[str, tuple[AddedText, ...]] = ADDED_TEXTS,
                      folder: Path = TEXTS_DIR) -> None:
    """Add the reviewed upstream licence texts to the vendored code they belong to."""
    for c in comps:
        for v in c.vendored:
            entries = added.get(v.key)
            if not entries or v.error:
                continue
            problems = []
            for a in entries:
                path = folder / a.file
                if not path.is_file():
                    problems.append(f"added licence text {a.file} is missing from {folder.name}")
                elif sha256_of(path) != a.sha256:
                    problems.append(f"added licence text {a.file} does not match its reviewed checksum")
                else:
                    v.texts.append((f"{a.source} (upstream text, added at release)", path.read_text(errors="replace")))
            if problems:
                v.error = "; ".join(problems)
            else:
                v.complete = True
                v.note = ADDED_NOTES.get(v.key)


def gather() -> list[Component]:
    comps = cargo_components() + pub_components() + font_components()
    apply_added_texts(comps)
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


def _standard_sample(comps: list[Component], spdx: str) -> str | None:
    """A copy of a standard licence text from the components' own files."""
    for c in comps:
        for f in c.licence_files:
            text = f.read_text(errors="replace")
            if classify(text) == spdx and (spdx in (c.licence or "") or spdx == "BSL-1.0"):
                return text.strip()
    for c in comps:
        for v in c.vendored:
            for _, text in v.texts:
                if classify(text) == spdx:
                    return text.strip()
    return None


def notices(comps: list[Component]) -> str:
    out = [
        "handuFORGE: third-party notices",
        "",
        "This product includes the components below, each under its own licence.",
        "Licence texts follow each entry as they appear in the component's sources.",
        "C and C++ code that a crate carries and compiles into the product follows",
        "its crate, with the licence files or licence comments of its own sources.",
        "Components under MPL-2.0 are shipped unmodified; their source is available",
        "from the location given with them.",
        "",
    ]
    texts: dict[str, str] = {}

    def add_text(text: str, name: str, ref_name: str) -> None:
        text = text.strip()
        ref = texts.get(text)
        if ref:
            out.append(f"[{name}: same text as {ref}]")
        else:
            texts[text] = ref_name
            out.append(text)
        out.append("")

    for c in comps:
        out.append("=" * 78)
        out.append(f"{c.name} {c.version} ({c.ecosystem})")
        out.append(f"Licence: {c.licence or 'unknown'}")
        if c.source and c.source.startswith("http"):
            out.append(f"Source: {c.source}")
        out.append("")
        for f in c.licence_files:
            add_text(f.read_text(errors="replace"), f.name, f"{c.name} {c.version}")
        if not c.licence_files:
            out.append(f"[no licence file in the package; licence declared as {c.licence}; see the standard texts at the end]")
            out.append("")
        for v in c.vendored:
            out.append("-" * 78)
            out.append(f"Bundled in {c.name} {c.version}: {v.path}")
            out.append("")
            if v.note:
                out.append(f"[{v.note}]")
                out.append("")
            for origin, text in v.texts:
                out.append(f"From {origin}:")
                add_text(text, origin, f"{c.name} {c.version} {origin}")
            if v.error:
                out.append(f"[Not read: {v.error}.]")
                out.append("")
            elif not v.complete:
                out.append(f"[{REVIEWED_TEXT_GAPS.get(v.key, 'Licence text not found in the sources; not reviewed.')}]")
                out.append("")
    # The standard texts, for packages that declare a licence without a file and
    # for vendored code whose source comments name the licence.
    out.append("=" * 78)
    out.append("Standard licence texts")
    out.append("")
    for spdx in STANDARD_TEXTS:
        sample = _standard_sample(comps, spdx)
        if sample is not None:
            out.append(f"--- {spdx} ---")
            out.append(sample)
            out.append("")
    return "\n".join(out) + "\n"


def check(comps: list[Component]) -> list[str]:
    bad = []
    for c in comps:
        for v in c.vendored:
            if v.error:
                bad.append(f"{c.ecosystem}:{c.name} {c.version}: bundled {v.path}: {v.error}")
            elif not v.complete and v.key not in REVIEWED_TEXT_GAPS:
                bad.append(
                    f"{c.ecosystem}:{c.name} {c.version}: bundled {v.path} names a licence text its sources do not carry"
                    " (find the text, or review it and add it to REVIEWED_TEXT_GAPS)"
                )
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
    for spdx in STANDARD_TEXTS:
        if _standard_sample(comps, spdx) is None:
            bad.append(f"no copy of the {spdx} text among the components for the notices' appendix")
    return bad


def text_gaps(comps: list[Component]) -> list[str]:
    """Bundled code whose licence text is not in its sources (reviewed or not)."""
    return [v.key for c in comps for v in c.vendored if not v.complete and not v.error]


def gap_counts(comps: list[Component], reviewed: dict[str, str] = REVIEWED_TEXT_GAPS) -> dict[str, int]:
    """Text gaps by review state: covered (the text is in the notices by another
    route), open (still to be added), and not reviewed."""
    counts = {"covered": 0, "open": 0, "not reviewed": 0}
    for g in text_gaps(comps):
        note = reviewed.get(g)
        counts["not reviewed" if note is None else "covered" if note.startswith("Covered:") else "open"] += 1
    return counts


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
        bundled = sum(len(c.vendored) for c in comps)
        gaps = text_gaps(comps)
        for g in gaps:
            print(f"note: {g}: {REVIEWED_TEXT_GAPS.get(g, 'not reviewed')}", file=sys.stderr)
        g = gap_counts(comps)
        print(f"{len(comps)} components ({', '.join(f'{v} {k}' for k, v in sorted(counts.items()))}); "
              f"{bundled} bundled C/C++ libraries; licence-text gaps: {g['open']} open, "
              f"{g['covered']} reviewed as covered, {g['not reviewed']} not reviewed; "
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
