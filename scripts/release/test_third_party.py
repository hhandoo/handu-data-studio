#!/usr/bin/env python3
"""Tests of third_party.py: licence expressions, licence texts, and the
release's real components (needs cargo and flutter on PATH)."""

import json
import os
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import third_party as tp  # noqa: E402


class Expressions(unittest.TestCase):
    def test_or_needs_one_allowed_choice_and_needs_all(self):
        self.assertTrue(tp.allowed("MIT OR Apache-2.0"))
        self.assertTrue(tp.allowed("MIT/Apache-2.0"))
        self.assertTrue(tp.allowed("MIT OR Apache-2.0 OR LGPL-2.1-or-later"))
        self.assertTrue(tp.allowed("(MIT OR Apache-2.0) AND Unicode-3.0"))
        self.assertTrue(tp.allowed("Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT"))
        self.assertFalse(tp.allowed("GPL-3.0-only"))
        self.assertFalse(tp.allowed("MIT AND GPL-2.0-only"))
        self.assertFalse(tp.allowed("AGPL-3.0-or-later OR SSPL-1.0"))
        self.assertFalse(tp.allowed("LGPL-2.1-or-later"))
        # A WITH exception is its own licence: only the listed ones pass.
        self.assertFalse(tp.allowed("GPL-2.0-only WITH Classpath-exception-2.0"))

    def test_a_reviewed_licence_is_accepted_only_for_its_component(self):
        libgit2 = tp.overrides()["cargo:libgit2-sys"]
        accept = tp.ALLOWED | frozenset(libgit2["accept"])
        self.assertTrue(tp.allowed(libgit2["licence"], accept))
        # Not for any other component.
        self.assertFalse(tp.allowed(libgit2["licence"]))
        self.assertFalse(tp.allowed("LGPL-2.1-or-later"))

    def test_malformed_expressions_are_refused(self):
        for bad in ("(MIT OR Apache-2.0", "MIT OR", "MIT Apache-2.0"):
            with self.assertRaises(ValueError, msg=bad):
                tp.allowed(bad)

    def test_licence_texts_are_recognised(self):
        self.assertEqual(tp.classify("Permission is hereby granted, free of charge, to any person"), "MIT")
        self.assertEqual(tp.classify("Apache License\n Version 2.0, January 2004"), "Apache-2.0")
        self.assertEqual(
            tp.classify("Redistribution and use in source and binary forms ... Neither the name of Google"),
            "BSD-3-Clause",
        )
        self.assertEqual(tp.classify("Redistribution and use in source and binary forms, with or without"), "BSD-2-Clause")
        self.assertIsNone(tp.classify("All rights reserved."))


@unittest.skipUnless(shutil.which("cargo") and shutil.which(os.environ.get("FLUTTER", "flutter")), "needs cargo and flutter")
class Release(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.comps = tp.gather()

    def test_the_shipped_components_meet_the_policy(self):
        self.assertEqual(tp.check(self.comps), [])
        names = {(c.ecosystem, c.name) for c in self.comps}
        # What ships, and what does not.
        for expected in (("cargo", "duckdb"), ("cargo", "rusqlite"), ("cargo", "git2"), ("pub", "window_manager"), ("font", "Inter")):
            self.assertIn(expected, names)
        for dev_only in (("cargo", "tempfile_dev_only_never"), ("pub", "flutter_test"), ("pub", "flutter_lints")):
            self.assertNotIn(dev_only, names)
        self.assertFalse(any(c.ecosystem == "cargo" and c.name.startswith("hds") for c in self.comps), "own crates are not third-party")

    def test_the_sbom_is_cyclonedx_with_every_component(self):
        bom = tp.sbom(self.comps)
        self.assertEqual((bom["bomFormat"], bom["specVersion"]), ("CycloneDX", "1.5"))
        self.assertEqual(len(bom["components"]), len(self.comps))
        refs = [c["bom-ref"] for c in bom["components"]]
        self.assertEqual(len(refs), len(set(refs)), "bom-refs are unique")
        for c in bom["components"]:
            self.assertTrue(c["purl"].startswith(("pkg:cargo/", "pkg:pub/", "pkg:generic/")))
            self.assertEqual(len(c["licenses"]), 1, c["name"])
        json.dumps(bom)

    def test_the_notices_name_every_component_with_its_text(self):
        with tempfile.TemporaryDirectory() as d:
            out = Path(d) / "notices.txt"
            self.assertEqual(tp.main(["notices", str(out)]), 0)
            text = out.read_text()
        for c in self.comps:
            self.assertIn(f"{c.name} {c.version} ({c.ecosystem})", text)
        self.assertIn("SIL OPEN FONT LICENSE", text.upper())
        self.assertIn("--- Apache-2.0 ---", text)
        self.assertIn("--- MIT ---", text)


if __name__ == "__main__":
    unittest.main()
