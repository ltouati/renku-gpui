#!/usr/bin/env python3
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
"""Parse `cargo test` output and publish a structured per-test list to GitHub Actions."""

from __future__ import annotations

import argparse
import os
import pathlib
import re
import sys
from dataclasses import dataclass

ANSI_RE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
RUNNING_RE = re.compile(r"^\s*Running\s+(?:unittests\s+)?(.+?)\s+\(([^)]+)\)\s*$")
DOCTEST_RE = re.compile(r"^\s*Doc-tests\s+(.+?)\s*$")
TEST_LINE_RE = re.compile(r"^test\s+(.+?)\s+\.\.\.\s+(ok|FAILED|ignored)\b")

# GitHub Step Summary hard limit is 1 MiB; stay well below it.
MAX_SUMMARY_BYTES = 750_000


@dataclass(frozen=True)
class TestCase:
    suite: str
    name: str
    status: str  # "ok" | "FAILED" | "ignored"


def strip_ansi(text: str) -> str:
    return ANSI_RE.sub("", text)


def _format_suite(target_src: str, binary_path: str) -> str:
    base = pathlib.Path(binary_path).name
    crate = re.sub(r"-[0-9a-f]{8,}$", "", base)
    src = target_src.strip()
    if crate and src:
        return f"{crate} ({src})"
    return crate or src or "default"


def parse_cargo_test_log(raw_text: str) -> list[TestCase]:
    cases: list[TestCase] = []
    current_suite = "default"
    for raw_line in raw_text.splitlines():
        line = strip_ansi(raw_line).rstrip("\r")
        m_run = RUNNING_RE.match(line)
        if m_run:
            current_suite = _format_suite(m_run.group(1), m_run.group(2))
            continue
        m_doc = DOCTEST_RE.match(line)
        if m_doc:
            current_suite = f"doc-tests ({m_doc.group(1).strip()})"
            continue
        m_test = TEST_LINE_RE.match(line)
        if m_test:
            cases.append(
                TestCase(
                    suite=current_suite,
                    name=m_test.group(1).strip(),
                    status=m_test.group(2),
                )
            )
    return cases


def _md_escape(value: str) -> str:
    return value.replace("|", "\\|").replace("`", "\\`")


def render_markdown(cases: list[TestCase], title: str, exit_code: int) -> str:
    passed = sum(1 for c in cases if c.status == "ok")
    failed = sum(1 for c in cases if c.status == "FAILED")
    ignored = sum(1 for c in cases if c.status == "ignored")
    total = len(cases)

    if exit_code != 0 or failed > 0:
        badge = f"❌ {failed} failed, {passed} passed"
    else:
        badge = f"✅ {passed} passed"
    if ignored:
        badge += f", ⏭️ {ignored} ignored"

    lines: list[str] = [f"### {title} — {badge}", ""]

    if total == 0:
        if exit_code != 0:
            lines.append("⚠️ Build or test command failed before any test cases ran (see job logs).")
        else:
            lines.append("No individual test cases detected in `cargo test` output.")
        lines.append("")
        return "\n".join(lines)

    # Highlight failed tests at the top so they are never missed.
    failed_cases = [c for c in cases if c.status == "FAILED"]
    if failed_cases:
        lines.append("#### Failed Tests")
        lines.append("")
        lines.append("| Result | Suite | Test |")
        lines.append("| :---: | :--- | :--- |")
        for c in failed_cases:
            lines.append(f"| ❌ | `{_md_escape(c.suite)}` | `{_md_escape(c.name)}` |")
        lines.append("")

    # Per-suite rollup table.
    suites_order: list[str] = []
    suite_stats: dict[str, list[int]] = {}
    for c in cases:
        if c.suite not in suite_stats:
            suites_order.append(c.suite)
            suite_stats[c.suite] = [0, 0, 0]
        idx = 0 if c.status == "ok" else (1 if c.status == "FAILED" else 2)
        suite_stats[c.suite][idx] += 1

    if len(suites_order) > 1:
        lines.append("| Suite | ✅ Passed | ❌ Failed | ⏭️ Ignored |")
        lines.append("| :--- | ---: | ---: | ---: |")
        for s in suites_order:
            ok_n, fail_n, ign_n = suite_stats[s]
            lines.append(f"| `{_md_escape(s)}` | {ok_n} | {fail_n} | {ign_n} |")
        lines.append("")

    open_attr = " open" if (total <= 120 or failed > 0) else ""
    lines.append(f"<details{open_attr}>")
    lines.append(f"<summary>All {total} Rust tests ({passed} passed, {failed} failed, {ignored} ignored)</summary>")
    lines.append("")
    lines.append("| Result | Suite | Test |")
    lines.append("| :---: | :--- | :--- |")

    used_bytes = sum(len(l.encode("utf-8")) + 1 for l in lines)
    truncated = 0
    for c in cases:
        icon = "✅" if c.status == "ok" else ("❌" if c.status == "FAILED" else "⏭️")
        row = f"| {icon} | `{_md_escape(c.suite)}` | `{_md_escape(c.name)}` |"
        row_bytes = len(row.encode("utf-8")) + 1
        if used_bytes + row_bytes > MAX_SUMMARY_BYTES:
            truncated += 1
            continue
        lines.append(row)
        used_bytes += row_bytes

    if truncated > 0:
        lines.append("")
        lines.append(f"_… {truncated} additional tests omitted to stay within GitHub Step Summary size limits._")

    lines.append("")
    lines.append("</details>")
    lines.append("")
    return "\n".join(lines)


def print_console_checklist(cases: list[TestCase]) -> None:
    if not cases:
        return
    passed = sum(1 for c in cases if c.status == "ok")
    failed = sum(1 for c in cases if c.status == "FAILED")
    ignored = sum(1 for c in cases if c.status == "ignored")
    print("================ Rust Test Checklist ================")
    for c in cases:
        mark = "✓ PASS" if c.status == "ok" else ("✗ FAIL" if c.status == "FAILED" else "○ SKIP")
        print(f"  {mark}: [{c.suite}] {c.name}")
    print("-----------------------------------------------------")
    print(f"  Total: {passed} passed, {failed} failed, {ignored} ignored")
    print("=====================================================")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--log", required=True, help="Path to captured cargo test output log")
    ap.add_argument("--title", default="Rust Unit & Integration Tests")
    ap.add_argument("--exit-code", type=int, default=0)
    ap.add_argument("--summary-file", default=os.environ.get("GITHUB_STEP_SUMMARY", ""))
    args = ap.parse_args()

    raw = pathlib.Path(args.log).read_text(encoding="utf-8", errors="replace")
    cases = parse_cargo_test_log(raw)
    print_console_checklist(cases)

    if args.summary_file:
        md = render_markdown(cases, args.title, args.exit_code)
        with open(args.summary_file, "a", encoding="utf-8") as fh:
            fh.write(md)

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
