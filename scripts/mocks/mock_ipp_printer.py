#!/usr/bin/env python3
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
"""Mock IPP 2.0 / AirPrint HTTP + IPPS TLS printer for RenkuAirPrint & RenkuPreview E2E tests.

Implements binary IPP 2.0 encoding/decoding for:
  - Get-Printer-Attributes (0x000B)
  - Validate-Job           (0x0004)
  - Print-Job              (0x0002) — saves submitted PDF/PWG/URF bytes & SHA-256
  - Cancel-Job             (0x0008) — cancels held/processing jobs (state=7)
  - Get-Job-Attributes     (0x0009) — returns current job-state & job-state-reasons
  - GET  /_mock/report              — JSON report of probes, jobs, cancellations & TLS fp
  - POST /_mock/config              — configure hold_jobs (true/false)
  - POST /_mock/rotate-cert         — rotate IPPS self-signed P-256 cert for TOFU mismatch tests
"""

from __future__ import annotations

import argparse
import hashlib
import http.server
import json
import pathlib
import signal
import ssl
import struct
import subprocess
import sys
import tempfile
import threading
from typing import Any

# IPP Operation IDs
OP_PRINT_JOB = 0x0002
OP_VALIDATE_JOB = 0x0004
OP_CANCEL_JOB = 0x0008
OP_GET_JOB_ATTRIBUTES = 0x0009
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


def generate_self_signed_p256(cert_dir: pathlib.Path, seq: int) -> tuple[pathlib.Path, pathlib.Path, str]:
    cert_path = cert_dir / f"mock_ipps_{seq}.crt"
    key_path = cert_dir / f"mock_ipps_{seq}.key"
    der_path = cert_dir / f"mock_ipps_{seq}.der"
    subprocess.run(
        [
            "openssl",
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-nodes",
            "-keyout",
            str(key_path),
            "-out",
            str(cert_path),
            "-days",
            "2",
            "-subj",
            f"/CN=MockAirPrintLaser-{seq}",
        ],
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    subprocess.run(
        ["openssl", "x509", "-in", str(cert_path), "-outform", "DER", "-out", str(der_path)],
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    fp = hashlib.sha256(der_path.read_bytes()).hexdigest().lower()
    return cert_path, key_path, fp


def _enc_attr(tag: int, name: str, value: bytes) -> bytes:
    nb = name.encode("utf-8")
    return struct.pack(">BH", tag, len(nb)) + nb + struct.pack(">H", len(value)) + value


def _enc_multi(tag: int, name: str, values: list[bytes]) -> bytes:
    out = bytearray()
    for i, v in enumerate(values):
        out.extend(_enc_attr(tag, name if i == 0 else "", v))
    return bytes(out)


def parse_ipp_request(data: bytes) -> tuple[int, int, int, dict[str, bytes], bytes]:
    """Returns (version_raw, op_id, req_id, attrs_map, document_bytes)."""
    if len(data) < 9:
        raise ValueError("IPP request too short")
    ver, op_id, req_id = struct.unpack(">HHI", data[:8])
    pos = 8
    attrs: dict[str, bytes] = {}
    last_name = ""
    while pos < len(data):
        tag = data[pos]
        pos += 1
        if tag == TAG_END_OF_ATTRS:
            return ver, op_id, req_id, attrs, data[pos:]
        if tag < 0x10:
            continue
        if pos + 2 > len(data):
            break
        nlen = struct.unpack(">H", data[pos : pos + 2])[0]
        pos += 2
        name = data[pos : pos + nlen].decode("utf-8", errors="replace")
        pos += nlen
        if name:
            last_name = name
        if pos + 2 > len(data):
            break
        vlen = struct.unpack(">H", data[pos : pos + 2])[0]
        pos += 2
        val = data[pos : pos + vlen]
        pos += vlen
        if last_name:
            attrs[last_name] = val
    return ver, op_id, req_id, attrs, b""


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
    def __init__(self, printer_name: str, port: int, out_dir: pathlib.Path, cert_dir: pathlib.Path):
        self.lock = threading.Lock()
        self.printer_name = printer_name
        self.port = port
        self.tls_port: int = 0
        self.out_dir = out_dir
        self.out_dir.mkdir(parents=True, exist_ok=True)
        self.cert_dir = cert_dir
        self.cert_seq = 0
        self.tls_fingerprint: str = ""
        self.tls_ctx: ssl.SSLContext | None = None
        self.hold_jobs: bool = False
        self.probes: int = 0
        self.validations: int = 0
        self.cancellations: int = 0
        self.jobs: list[dict[str, Any]] = []

    def rotate_tls_cert(self) -> str:
        with self.lock:
            self.cert_seq += 1
            seq = self.cert_seq
        cert_path, key_path, fp = generate_self_signed_p256(self.cert_dir, seq)
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(certfile=str(cert_path), keyfile=str(key_path))
        with self.lock:
            self.tls_ctx = ctx
            self.tls_fingerprint = fp
        return fp

    def printer_attrs_bytes(self, is_tls: bool = False) -> bytes:
        scheme = "ipps" if is_tls else "ipp"
        port = self.tls_port if (is_tls and self.tls_port) else self.port
        uri = f"{scheme}://10.0.2.2:{port}/ipp/print".encode("utf-8")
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
                "tls_port": self.tls_port,
                "tls_fingerprint": self.tls_fingerprint,
                "hold_jobs": self.hold_jobs,
                "probes": self.probes,
                "validations": self.validations,
                "cancellations": self.cancellations,
                "jobs": list(self.jobs),
            }

    def write_report(self, path: pathlib.Path | None) -> None:
        if path is None:
            return
        path.parent.mkdir(parents=True, exist_ok=True)
        payload = json.dumps(self.snapshot(), indent=2)
        tmp = path.with_name(f".{path.name}.{threading.get_ident()}.tmp")
        tmp.write_text(payload, encoding="utf-8")
        tmp.replace(path)


class DynamicTlsHTTPServer(http.server.ThreadingHTTPServer):
    """Wraps each accepted TCP connection with the latest rotatable SSLContext."""

    def __init__(self, addr: tuple[str, int], handler: Any, state: MockIppState):
        self._state = state
        super().__init__(addr, handler)

    def get_request(self):
        newsock, addr = self.socket.accept()
        with self._state.lock:
            ctx = self._state.tls_ctx
        if ctx is not None:
            newsock = ctx.wrap_socket(newsock, server_side=True)
        return newsock, addr


def make_handler(state: MockIppState, report_path: pathlib.Path | None, is_tls: bool = False):
    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, fmt: str, *args: Any) -> None:
            sys.stderr.write(f"[mock-ipp{'s' if is_tls else ''}] {fmt % args}\n")

        def _send_json(self, code: int, obj: Any) -> None:
            raw = json.dumps(obj).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def do_GET(self) -> None:
            if self.path == "/_mock/report":
                self._send_json(200, state.snapshot())
                return
            body = b"Renku Mock AirPrint Printer Ready\n"
            self.send_response(200)
            self.send_header("Content-Type", "text/plain")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def _read_body(self) -> bytes:
            te = self.headers.get("Transfer-Encoding", "").lower()
            if "chunked" in te:
                buf = bytearray()
                while True:
                    size_line = self.rfile.readline()
                    if not size_line:
                        break
                    size_token = size_line.split(b";", 1)[0].strip()
                    if not size_token:
                        continue
                    chunk_len = int(size_token, 16)
                    if chunk_len == 0:
                        while True:
                            trailer = self.rfile.readline()
                            if not trailer or trailer in (b"\r\n", b"\n"):
                                break
                        break
                    buf.extend(self.rfile.read(chunk_len))
                    # Consume trailing CRLF after chunk data
                    crlf = self.rfile.read(2)
                    if crlf and crlf != b"\r\n" and crlf[:1] == b"\n":
                        pass
                return bytes(buf)
            cl = int(self.headers.get("Content-Length", "0"))
            return self.rfile.read(cl) if cl > 0 else b""

        def do_POST(self) -> None:
            raw = self._read_body()

            if self.path == "/_mock/config":
                try:
                    cfg = json.loads(raw.decode("utf-8")) if raw else {}
                except Exception:
                    self._send_json(400, {"error": "invalid json"})
                    return
                with state.lock:
                    if "hold_jobs" in cfg:
                        state.hold_jobs = bool(cfg["hold_jobs"])
                state.write_report(report_path)
                self._send_json(200, {"ok": True, "hold_jobs": state.hold_jobs})
                return

            if self.path == "/_mock/rotate-cert":
                new_fp = state.rotate_tls_cert()
                state.write_report(report_path)
                self._send_json(200, {"ok": True, "tls_fingerprint": new_fp})
                return

            try:
                _ver, op_id, req_id, attrs, doc = parse_ipp_request(raw)
            except ValueError:
                self.send_response(400)
                self.send_header("Content-Length", "0")
                self.end_headers()
                return

            if op_id == OP_GET_PRINTER_ATTRIBUTES:
                with state.lock:
                    state.probes += 1
                state.write_report(report_path)
                resp = build_ipp_response(req_id, 0x0000, printer_attrs=state.printer_attrs_bytes(is_tls=is_tls))
            elif op_id == OP_VALIDATE_JOB:
                with state.lock:
                    state.validations += 1
                state.write_report(report_path)
                resp = build_ipp_response(req_id, 0x0000)
            elif op_id == OP_PRINT_JOB:
                with state.lock:
                    job_id = len(state.jobs) + 1
                    fmt = detect_doc_format(doc)
                    job_state = 5 if state.hold_jobs else 9  # 5=processing, 9=completed
                    dest = state.out_dir / f"ipp_job_{job_id}.bin"
                    dest.write_bytes(doc)
                    state.jobs.append(
                        {
                            "job_id": job_id,
                            "bytes": len(doc),
                            "format": fmt,
                            "state": job_state,
                            "tls": is_tls,
                            "sha256": hashlib.sha256(doc).hexdigest(),
                        }
                    )
                state.write_report(report_path)
                j_attrs = (
                    _enc_attr(VAL_INTEGER, "job-id", struct.pack(">i", job_id))
                    + _enc_attr(VAL_ENUM, "job-state", struct.pack(">i", job_state))
                    + _enc_attr(
                        VAL_KEYWORD,
                        "job-state-reasons",
                        b"job-printing" if job_state == 5 else b"job-completed-successfully",
                    )
                )
                resp = build_ipp_response(req_id, 0x0000, job_attrs=j_attrs)
            elif op_id == OP_GET_JOB_ATTRIBUTES:
                jid = struct.unpack(">i", attrs["job-id"])[0] if len(attrs.get("job-id", b"")) == 4 else -1
                with state.lock:
                    found = next((j for j in state.jobs if j["job_id"] == jid), None)
                if found is None:
                    resp = build_ipp_response(req_id, 0x0406)  # client-error-not-found
                else:
                    js = int(found["state"])
                    reason = (
                        b"job-canceled-by-user"
                        if js == 7
                        else (b"job-printing" if js == 5 else b"job-completed-successfully")
                    )
                    j_attrs = (
                        _enc_attr(VAL_INTEGER, "job-id", struct.pack(">i", jid))
                        + _enc_attr(VAL_ENUM, "job-state", struct.pack(">i", js))
                        + _enc_attr(VAL_KEYWORD, "job-state-reasons", reason)
                    )
                    resp = build_ipp_response(req_id, 0x0000, job_attrs=j_attrs)
            elif op_id == OP_CANCEL_JOB:
                jid = struct.unpack(">i", attrs["job-id"])[0] if len(attrs.get("job-id", b"")) == 4 else -1
                with state.lock:
                    found = next((j for j in state.jobs if j["job_id"] == jid), None)
                    if found is None:
                        status_code = 0x0406
                    elif found["state"] in (7, 8, 9):
                        status_code = 0x0404  # client-error-not-possible
                    else:
                        found["state"] = 7  # canceled
                        state.cancellations += 1
                        status_code = 0x0000
                state.write_report(report_path)
                resp = build_ipp_response(req_id, status_code)
            else:
                resp = build_ipp_response(req_id, 0x0501)

            self.send_response(200)
            self.send_header("Content-Type", "application/ipp")
            self.send_header("Content-Length", str(len(resp)))
            self.end_headers()
            self.wfile.write(resp)

    return Handler


def start_server(
    bind: str,
    port: int,
    name: str,
    out_dir: pathlib.Path,
    report_path: pathlib.Path | None,
    tls_port: int | None = 0,
) -> tuple[
    http.server.ThreadingHTTPServer,
    DynamicTlsHTTPServer | None,
    MockIppState,
    tempfile.TemporaryDirectory,
]:
    cert_tmp = tempfile.TemporaryDirectory(prefix="mock_ipps_")
    httpd = http.server.ThreadingHTTPServer((bind, port), http.server.BaseHTTPRequestHandler)
    actual_port = httpd.server_address[1]
    state = MockIppState(name, actual_port, out_dir, pathlib.Path(cert_tmp.name))
    httpd.RequestHandlerClass = make_handler(state, report_path, is_tls=False)

    httpsd: DynamicTlsHTTPServer | None = None
    if tls_port is not None:
        state.rotate_tls_cert()
        httpsd = DynamicTlsHTTPServer((bind, tls_port), make_handler(state, report_path, is_tls=True), state)
        state.tls_port = httpsd.server_address[1]

    state.write_report(report_path)
    return httpd, httpsd, state, cert_tmp


def main() -> int:
    ap = argparse.ArgumentParser(description="Mock IPP 2.0 / AirPrint HTTP+IPPS printer")
    ap.add_argument("--bind", default="0.0.0.0")
    ap.add_argument("--port", type=int, default=16310)
    ap.add_argument("--tls-port", type=int, default=0)
    ap.add_argument("--name", default="Mock AirPrint Laser")
    ap.add_argument("--out-dir", type=pathlib.Path, required=True)
    ap.add_argument("--report", type=pathlib.Path, default=None)
    args = ap.parse_args()

    httpd, httpsd, state, cert_tmp = start_server(
        args.bind, args.port, args.name, args.out_dir, args.report, tls_port=args.tls_port
    )
    if httpsd is not None:
        threading.Thread(target=httpsd.serve_forever, daemon=True).start()

    sys.stdout.write(
        json.dumps(
            {
                "port": state.port,
                "tls_port": state.tls_port,
                "tls_fingerprint": state.tls_fingerprint,
                "name": state.printer_name,
            }
        )
        + "\n"
    )
    sys.stdout.flush()

    def _stop(*_a: Any) -> None:
        threading.Thread(target=httpd.shutdown, daemon=True).start()
        if httpsd is not None:
            threading.Thread(target=httpsd.shutdown, daemon=True).start()

    signal.signal(signal.SIGTERM, _stop)
    signal.signal(signal.SIGINT, _stop)
    try:
        httpd.serve_forever()
    finally:
        state.write_report(args.report)
        httpd.server_close()
        if httpsd is not None:
            httpsd.server_close()
        cert_tmp.cleanup()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
