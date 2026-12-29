#!/usr/bin/env python3
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
"""Unit tests for Rust test list and QEMU E2E screenshot summary renderers."""

from __future__ import annotations

import importlib.util
import pathlib
import struct
import tempfile
import unittest

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent


def _load_module(name: str, path: pathlib.Path):
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    import sys

    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


rust_sum = _load_module(
    "rust_test_summarize",
    REPO_ROOT / ".github" / "actions" / "rust-test-summary" / "summarize.py",
)
e2e_sum = _load_module(
    "render_e2e_summary",
    REPO_ROOT / "scripts" / "render-e2e-summary.py",
)


class SummaryRendererTests(unittest.TestCase):
    def test_parse_and_render_rust_cargo_test_log(self) -> None:
        sample = (
            "   Compiling renku-demo v0.1.0\n"
            "     Running unittests src/lib.rs (target/debug/deps/renku_demo-9a1b2c3d4e5f)\n"
            "running 3 tests\n"
            "test \x1b[32malpha::one\x1b[0m ... \x1b[32mok\x1b[0m\n"
            "test beta::two ... FAILED\n"
            "test gamma::skip_me ... ignored\n"
            "     Running tests/integration.rs (target/debug/deps/integration-abcdef1234)\n"
            "running 1 test\n"
            "test end_to_end_smoke ... ok\n"
            "   Doc-tests renku_demo\n"
            "running 1 test\n"
            "test src/lib.rs - greet (line 10) ... ok\n"
        )
        cases = rust_sum.parse_cargo_test_log(sample)
        self.assertEqual(len(cases), 5)
        self.assertEqual(cases[0].suite, "renku_demo (src/lib.rs)")
        self.assertEqual(cases[0].name, "alpha::one")
        self.assertEqual(cases[0].status, "ok")
        self.assertEqual(cases[1].status, "FAILED")
        self.assertEqual(cases[2].status, "ignored")
        self.assertEqual(cases[3].suite, "integration (tests/integration.rs)")
        self.assertEqual(cases[4].suite, "doc-tests (renku_demo)")

        md = rust_sum.render_markdown(cases, "Rust Unit Tests", exit_code=101)
        self.assertIn("### Rust Unit Tests — ❌ 1 failed, 3 passed, ⏭️ 1 ignored", md)
        self.assertIn("#### Failed Tests", md)
        self.assertIn("`beta::two`", md)
        self.assertIn("<details open>", md)
        self.assertIn("`end_to_end_smoke`", md)

    def test_render_e2e_summary_with_linked_screenshots(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            guest = pathlib.Path(td)
            cases_tsv = guest / "cases.tsv"
            cases_tsv.write_text(
                "PASS\tDaemon startup & ping\t2\n"
                "FAIL\tBroken edge case\t5\n",
                encoding="utf-8",
            )
            # Minimal valid PNG signature + IHDR (1280x800)
            png1 = guest / "app_light_fr.png"
            png1.write_bytes(b"\x89PNG\r\n\x1a\n" + struct.pack(">I", 13) + b"IHDR" + struct.pack(">II", 1280, 800) + b"\x00" * 10)
            png2 = guest / "app_dark_en.png"
            png2.write_bytes(b"\x89PNG\r\n\x1a\n" + struct.pack(">I", 13) + b"IHDR" + struct.pack(">II", 1024, 768) + b"\x00" * 10)

            cases = e2e_sum.parse_cases_tsv(cases_tsv)
            shots = sorted(guest.glob("*.png"))
            md = e2e_sum.render_e2e_summary(
                cases=cases,
                screenshots=shots,
                repo="ltouati/RenkuDemo",
                shot_sha="deadbeef1234",
                artifact_url="https://github.com/ltouati/RenkuDemo/actions/runs/1/artifacts/2",
            )
            self.assertIn("### QEMU E2E Test Cases — ❌ 1 failed, 1 passed", md)
            self.assertIn("| ✅ | Daemon startup & ping | 2s |", md)
            self.assertIn("| ❌ | Broken edge case | 5s |", md)
            self.assertIn("### E2E Screenshots (2)", md)
            self.assertIn("https://github.com/ltouati/RenkuDemo/blob/deadbeef1234/screenshots/app_light_fr.png", md)
            self.assertIn("https://raw.githubusercontent.com/ltouati/RenkuDemo/deadbeef1234/screenshots/app_light_fr.png", md)
            self.assertIn("1280×800", md)
            self.assertIn("1024×768", md)
            self.assertIn("Download `qemu-e2e-artifacts`", md)

            # Fallback when no branch SHA (e.g., fork PR) still links the artifact
            md_pr = e2e_sum.render_e2e_summary(
                cases=cases,
                screenshots=shots,
                repo="ltouati/RenkuDemo",
                shot_sha="",
                artifact_url="https://github.com/ltouati/RenkuDemo/actions/runs/1/artifacts/2",
            )
            self.assertIn("[`app_light_fr.png`](https://github.com/ltouati/RenkuDemo/actions/runs/1/artifacts/2)", md_pr)


if __name__ == "__main__":
    unittest.main()
