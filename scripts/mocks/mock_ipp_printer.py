#!/usr/bin/env python3
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
"""Mock IPP 2.0 / AirPrint HTTP printer for RenkuAirPrint & RenkuPreview E2E tests.

Implements binary IPP 2.0 encoding/decoding for:
  - Get-Printer-Attributes (0x000B)
  - Validate-Job           (0x0004)
  - Print-Job              (0x0002) — saves submitted PDF/PWG/URF bytes & SHA-256
  - GET /_mock/report               — JSON report of probes & printed jobs
"""

from __future__ import annotations

import argparse
import hashlib
import http.server
import json
import pathlib
import signal
import struct
import sys
import threading
from typing import Any

# IPP Operation IDs
OP_PRINT_JOB = 0x0002
OP_VALIDATE_JOB = 0x0004
OP_GET_PRINTER_ATTRIBUTES = 0x000B

# IPP Tags
TAG_OPERATION_ATTRS = 0x01
TAG_JOB_ATTRS = 0x02
TAG_END_OF_ATTRS = 0x03
TAG_PRINTER_ATTRS = 0x04

VAL_INTEGER = 0x21
VAL_BOOLEAN = 0x22
VAL_ENUM = 0x23
VAL_TEXT_WITHOUT_LANG = 0x41
VAL_NAME_WITHOUT_LANG = 0x42
VAL_KEYWORD = 0x44
VAL_URI = 0x45
VAL_CHARSET = 0x47
VAL_NATURAL_LANG = 0x48
VAL_MIME_MEDIA_TYPE = 0x49


def _enc_attr(tag: int, name: str, value: bytes) -> bytes:
    nb = name.encode("utf-8")
    return struct.pack(">BH", tag, len(nb)) + nb + struct.pack(">H", len(value)) + value


def _enc_multi(tag: int, name: str, values: list[bytes]) -> bytes:
    out = bytearray()
    for i, v in enumerate(values):
        out.extend(_enc_attr(tag, name if i == 0 else "", v))
    return bytes(out)


def parse_ipp_request(data: bytes) -> tuple[int, int, int, bytes]:
    """Returns (version_raw, op_id, req_id, document_bytes)."""
    if len(data) < 9:
        raise ValueError("IPP request too short")
    ver, op_id, req_id = struct.unpack(">HHI", data[:8])
    pos = 8
    while pos < len(data):
        tag = data[pos]
        pos += 1
        if tag == TAG_END_OF_ATTRS:
            return ver, op_id, req_id, data[pos:]
        if tag < 0x10:
            continue
        if pos + 2 > len(data):
            break
        nlen = struct.unpack(">H", data[pos : pos + 2])[0]
        pos += 2 + nlen
        if pos + 2 > len(data):
            break
        vlen = struct.unpack(">H", data[pos : pos + 2])[0]
        pos += 2 + vlen
    return ver, op_id, req_id, b""


def build_ipp_response(req_id: int, status_code: int, printer_attrs: bytes = b"", job_attrs: bytes = b"") -> bytes:
    out = bytearray()
    out.extend(struct.pack(">BBHI", 2, 0, status_code, req_id))
    out.append(TAG_OPERATION_ATTRS)
    out.extend(_enc_attr(VAL_CHARSET, "attributes-charset", b"utf-8"))
    out.extend(_enc_attr(VAL_NATURAL_LANG, "attributes-natural-language", b"en"))
    if job_attrs:
        out.append(TAG_JOB_ATTRS)
        out.extend(job_attrs)
    if printer_attrs:
        out.append(TAG_PRINTER_ATTRS)
        out.extend(printer_attrs)
    out.append(TAG_END_OF_ATTRS)
    return bytes(out)


def detect_doc_format(doc: bytes) -> str:
    if doc.startswith(b"%PDF-"):
        return "application/pdf"
    if doc.startswith(b"UNIRAST"):
        return "image/urf"
    if doc.startswith(b"RaS2"):
        return "image/pwg-raster"
    if doc.startswith(b"\x89PNG"):
        return "image/png"
    return "application/octet-stream"


class MockIppState:
    def __init__(self, printer_name: str, port: int, out_dir: pathlib.Path):
        self.lock = threading.Lock()
        self.printer_name = printer_name
        self.port = port
        self.out_dir = out_dir
        self.out_dir.mkdir(parents=True, exist_ok=True)
        self.probes: int = 0
        self.validations: int = 0
        self.jobs: list[dict[str, Any]] = []

    def printer_attrs_bytes(self) -> bytes:
        uri = f"ipp://10.0.2.2:{self.port}/ipp/print".encode("utf-8")
        out = bytearray()
        out.extend(_enc_attr(VAL_URI, "printer-uri-supported", uri))
        out.extend(_enc_attr(VAL_NAME_WITHOUT_LANG, "printer-name", self.printer_name.encode("utf-8")))
        out.extend(_enc_attr(VAL_TEXT_WITHOUT_LANG, "printer-make-and-model", b"Renku Mock AirPrint Laser"))
        out.extend(_enc_attr(VAL_ENUM, "printer-state", struct.pack(">i", 3)))  # idle
        out.extend(_enc_attr(VAL_KEYWORD, "printer-state-reasons", b"none"))
        out.extend(_enc_attr(VAL_BOOLEAN, "color-supported", b"\x01"))
        out.extend(_enc_attr(VAL_MIME_MEDIA_TYPE, "document-format-default", b"application/pdf"))
        out.extend(
            _enc_multi(
                VAL_MIME_MEDIA_TYPE,
                "document-format-supported",
                [b"application/pdf", b"image/pwg-raster", b"image/urf", b"application/octet-stream"],
            )
        )
        out.extend(_enc_multi(VAL_KEYWORD, "sides-supported", [b"one-sided", b"two-sided-long-edge"]))
        out.extend(
            _enc_multi(VAL_KEYWORD, "media-supported", [b"iso_a4_210x297mm", b"na_letter_8.5x11in"])
        )
        out.extend(_enc_multi(VAL_KEYWORD, "urf-supported", [b"V1.4", b"CP1", b"W8", b"SRGB24", b"RS300"]))
        return bytes(out)

    def snapshot(self) -> dict[str, Any]:
        with self.lock:
            return {
                "printer_name": self.printer_name,
                "port": self.port,
                "probes": self.probes,
                "validations": self.validations,
                "jobs": list(self.jobs),
            }

    def write_report(self, path: pathlib.Path | None) -> None:
        if path is None:
            return
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(self.snapshot(), indent=2), encoding="utf-8")


def make_handler(state: MockIppState, report_path: pathlib.Path | None):
    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, fmt: str, *args: Any) -> None:
            sys.stderr.write(f"[mock-ipp] {fmt % args}\n")

        def do_GET(self) -> None:
            if self.path == "/_mock/report":
                raw = json.dumps(state.snapshot()).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)
                return
            body = b"Renku Mock AirPrint Printer Ready\n"
            self.send_response(200)
            self.send_header("Content-Type", "text/plain")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_POST(self) -> None:
            cl = int(self.headers.get("Content-Length", "0"))
            raw = self.rfile.read(cl) if cl > 0 else b""
            try:
                _ver, op_id, req_id, doc = parse_ipp_request(raw)
            except ValueError:
                self.send_response(400)
                self.send_header("Content-Length", "0")
                self.end_headers()
                return

            if op_id == OP_GET_PRINTER_ATTRIBUTES:
                with state.lock:
                    state.probes += 1
                state.write_report(report_path)
                resp = build_ipp_response(req_id, 0x0000, printer_attrs=state.printer_attrs_bytes())
            elif op_id == OP_VALIDATE_JOB:
                with state.lock:
                    state.validations += 1
                state.write_report(report_path)
                resp = build_ipp_response(req_id, 0x0000)
            elif op_id == OP_PRINT_JOB:
                with state.lock:
                    job_id = len(state.jobs) + 1
                    fmt = detect_doc_format(doc)
                    dest = state.out_dir / f"ipp_job_{job_id}.bin"
                    dest.write_bytes(doc)
                    state.jobs.append(
                        {
                            "job_id": job_id,
                            "bytes": len(doc),
                            "format": fmt,
                            "sha256": hashlib.sha256(doc).hexdigest(),
                        }
                    )
                state.write_report(report_path)
                j_attrs = (
                    _enc_attr(VAL_INTEGER, "job-id", struct.pack(">i", job_id))
                    + _enc_attr(VAL_ENUM, "job-state", struct.pack(">i", 9))  # completed
                )
                resp = build_ipp_response(req_id, 0x0000, job_attrs=j_attrs)
            else:
                resp = build_ipp_response(req_id, 0x0501)  # server-error-operation-not-supported

            self.send_response(200)
            self.send_header("Content-Type", "application/ipp")
            self.send_header("Content-Length", str(len(resp)))
            self.end_headers()
            self.wfile.write(resp)

    return Handler


def start_server(
    bind: str, port: int, name: str, out_dir: pathlib.Path, report_path: pathlib.Path | None
) -> tuple[http.server.ThreadingHTTPServer, MockIppState]:
    httpd = http.server.ThreadingHTTPServer((bind, port), http.server.BaseHTTPRequestHandler)
    actual_port = httpd.server_address[1]
    state = MockIppState(name, actual_port, out_dir)
    httpd.RequestHandlerClass = make_handler(state, report_path)
    state.write_report(report_path)
    return httpd, state


def main() -> int:
    ap = argparse.ArgumentParser(description="Mock IPP 2.0 / AirPrint HTTP printer")
    ap.add_argument("--bind", default="0.0.0.0")
    ap.add_argument("--port", type=int, default=16310)
    ap.add_argument("--name", default="Mock AirPrint Laser")
    ap.add_argument("--out-dir", type=pathlib.Path, required=True)
    ap.add_argument("--report", type=pathlib.Path, default=None)
    args = ap.parse_args()

    httpd, state = start_server(args.bind, args.port, args.name, args.out_dir, args.report)
    sys.stdout.write(json.dumps({"port": state.port, "name": state.printer_name}) + "\n")
    sys.stdout.flush()

    def _stop(*_a: Any) -> None:
        threading.Thread(target=httpd.shutdown, daemon=True).start()

    signal.signal(signal.SIGTERM, _stop)
    signal.signal(signal.SIGINT, _stop)
    try:
        httpd.serve_forever()
    finally:
        state.write_report(args.report)
        httpd.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
