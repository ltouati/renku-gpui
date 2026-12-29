#!/usr/bin/env python3
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
"""Render QEMU E2E test cases and clickable screenshot gallery into GitHub Step Summary."""

from __future__ import annotations

import argparse
import os
import pathlib
import struct
from urllib.parse import quote


def png_dimensions(path: pathlib.Path) -> tuple[int, int] | None:
    try:
        header = path.read_bytes()[:24]
    except OSError:
        return None
    if len(header) < 24 or header[:8] != b"\x89PNG\r\n\x1a\n" or header[12:16] != b"IHDR":
        return None
    w, h = struct.unpack(">II", header[16:24])
    return (w, h)


def format_size(num_bytes: int) -> str:
    if num_bytes < 1024:
        return f"{num_bytes} B"
    return f"{num_bytes / 1024.0:.1f} KB"


def _md_escape(value: str) -> str:
    return value.replace("|", "\\|")


def parse_cases_tsv(path: pathlib.Path) -> list[tuple[str, str, str]]:
    if not path.is_file():
        return []
    rows: list[tuple[str, str, str]] = []
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        if not line.strip():
            continue
        parts = line.split("\t")
        if len(parts) >= 3:
            rows.append((parts[0].strip(), parts[1].strip(), parts[2].strip()))
        elif len(parts) == 2:
            rows.append((parts[0].strip(), parts[1].strip(), "0"))
    return rows


def render_e2e_summary(
    cases: list[tuple[str, str, str]],
    screenshots: list[pathlib.Path],
    repo: str,
    shot_sha: str,
    artifact_url: str,
    shot_prefix: str = "screenshots",
) -> str:
    lines: list[str] = []

    if cases:
        passed = sum(1 for st, _, _ in cases if st == "PASS")
        failed = len(cases) - passed
        badge = f"✅ {passed}/{len(cases)} passed" if failed == 0 else f"❌ {failed} failed, {passed} passed"
        lines.append(f"### QEMU E2E Test Cases — {badge}")
        lines.append("")
        lines.append("| Result | Test Case | Duration |")
        lines.append("| :---: | :--- | ---: |")
        for st, name, dur in cases:
            icon = "✅" if st == "PASS" else "❌"
            lines.append(f"| {icon} | {_md_escape(name)} | {dur}s |")
        lines.append("")
    else:
        lines.append("### QEMU E2E Test Cases")
        lines.append("")
        lines.append("_No structured test cases were recorded (check job logs for boot or timeout details)._")
        lines.append("")

    if screenshots:
        lines.append(f"### E2E Screenshots ({len(screenshots)})")
        lines.append("")
        if repo and shot_sha:
            # Render a 2-column gallery of clickable inline thumbnails backed by the e2e-screenshots commit.
            lines.append("| Screenshot | Screenshot |")
            lines.append("| :---: | :---: |")
            cells: list[str] = []
            for p in screenshots:
                encoded = quote(p.name)
                blob_url = f"https://github.com/{repo}/blob/{shot_sha}/{shot_prefix}/{encoded}"
                raw_url = f"https://raw.githubusercontent.com/{repo}/{shot_sha}/{shot_prefix}/{encoded}"
                dims = png_dimensions(p)
                dim_str = f"{dims[0]}×{dims[1]}" if dims else "PNG"
                size_str = format_size(p.stat().st_size)
                cell = (
                    f'<a href="{blob_url}"><img src="{raw_url}" width="420" alt="{_md_escape(p.name)}" /></a>'
                    f"<br />[`{_md_escape(p.name)}`]({blob_url}) ({dim_str}, {size_str})"
                )
                cells.append(cell)
            for i in range(0, len(cells), 2):
                left = cells[i]
                right = cells[i + 1] if i + 1 < len(cells) else ""
                lines.append(f"| {left} | {right} |")
            lines.append("")
        else:
            lines.append("| Screenshot | Resolution | Size |")
            lines.append("| :--- | :---: | ---: |")
            for p in screenshots:
                dims = png_dimensions(p)
                dim_str = f"{dims[0]}×{dims[1]}" if dims else "PNG"
                size_str = format_size(p.stat().st_size)
                if artifact_url:
                    lines.append(f"| [`{_md_escape(p.name)}`]({artifact_url}) | {dim_str} | {size_str} |")
                else:
                    lines.append(f"| `{_md_escape(p.name)}` | {dim_str} | {size_str} |")
            lines.append("")

    if artifact_url:
        lines.append(f"📦 **Full E2E Artifacts (screenshots, guest/kernel logs & mock reports):** [Download `qemu-e2e-artifacts`]({artifact_url})")
        lines.append("")

    return "\n".join(lines)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--cases", required=True, help="Path to cases.tsv")
    ap.add_argument("--guest-dir", required=True, help="Path to guest artifacts directory containing *.png")
    ap.add_argument("--repo", default=os.environ.get("GITHUB_REPOSITORY", ""))
    ap.add_argument("--shot-sha", default="")
    ap.add_argument("--artifact-url", default="")
    ap.add_argument("--summary-file", default=os.environ.get("GITHUB_STEP_SUMMARY", ""))
    args = ap.parse_args()

    cases = parse_cases_tsv(pathlib.Path(args.cases))
    guest_dir = pathlib.Path(args.guest_dir)
    screenshots = sorted(guest_dir.glob("*.png")) if guest_dir.is_dir() else []

    if cases:
        for st, name, dur in cases:
            mark = "✓ PASS" if st == "PASS" else "✗ FAIL"
            print(f"  {mark}: {name} ({dur}s)")
    if screenshots:
        print(f"  Screenshots captured ({len(screenshots)}): {', '.join(p.name for p in screenshots)}")

    if args.summary_file:
        md = render_e2e_summary(
            cases=cases,
            screenshots=screenshots,
            repo=args.repo,
            shot_sha=args.shot_sha,
            artifact_url=args.artifact_url,
        )
        with open(args.summary_file, "a", encoding="utf-8") as fh:
            fh.write(md)

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
