#!/usr/bin/env python3
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
"""Mock LocalSend v2 HTTPS+mTLS peer for RenkuDrop QEMU E2E tests.

Supports:
  - Self-signed P-256 TLS certificate with optional client-cert auth (mTLS)
  - GET  /api/localsend/v2/info
  - POST /api/localsend/v2/register
  - POST /api/localsend/v2/prepare-upload (?pin=..., configurable PIN / decline)
  - POST /api/localsend/v2/upload?sessionId=...&fileId=...&token=...
  - POST /api/localsend/v2/cancel?sessionId=...
  - GET  /_mock/report             (JSON summary of all interactions & SHA-256s)
  - POST /_mock/config             (configure pin, decline, or reset counters)
  - POST /_mock/push-to-guest      (register, send_text, send_file, prepare_and_cancel)
"""

from __future__ import annotations

import argparse
import hashlib
import http.server
import json
import pathlib
import secrets
import signal
import ssl
import subprocess
import sys
import tempfile
import threading
import urllib.error
import urllib.parse
import urllib.request
from typing import Any


def generate_self_signed_p256(cert_dir: pathlib.Path) -> tuple[pathlib.Path, pathlib.Path, str]:
    cert_path = cert_dir / "mock_localsend.crt"
    key_path = cert_dir / "mock_localsend.key"
    der_path = cert_dir / "mock_localsend.der"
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
            "/CN=MockLocalSendPeer",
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
    fp = hashlib.sha256(der_path.read_bytes()).hexdigest().upper()
    return cert_path, key_path, fp


class MockLocalSendState:
    def __init__(
        self,
        alias: str,
        port: int,
        fingerprint: str,
        out_dir: pathlib.Path,
        cert_path: pathlib.Path,
        key_path: pathlib.Path,
    ):
        self.lock = threading.Lock()
        self.alias = alias
        self.port = port
        self.fingerprint = fingerprint
        self.out_dir = out_dir
        self.out_dir.mkdir(parents=True, exist_ok=True)
        self.cert_path = cert_path
        self.key_path = key_path
        self.require_pin: str | None = None
        self.decline: bool = False
        self.sessions: dict[str, dict[str, Any]] = {}
        self.registrations: list[dict[str, Any]] = []
        self.uploads: list[dict[str, Any]] = []
        self.text_offers: list[dict[str, Any]] = []
        self.cancellations: list[str] = []
        self.rejected_pins: int = 0
        self.declined_offers: int = 0

    def info_dto(self) -> dict[str, Any]:
        return {
            "alias": self.alias,
            "version": "2.1",
            "deviceModel": "Mock iPhone",
            "deviceType": "mobile",
            "fingerprint": self.fingerprint,
            "port": self.port,
            "protocol": "https",
            "download": False,
        }

    def snapshot(self) -> dict[str, Any]:
        with self.lock:
            return {
                "alias": self.alias,
                "port": self.port,
                "fingerprint": self.fingerprint,
                "require_pin": self.require_pin,
                "decline": self.decline,
                "registrations": list(self.registrations),
                "uploads": list(self.uploads),
                "text_offers": list(self.text_offers),
                "cancellations": list(self.cancellations),
                "rejected_pins": self.rejected_pins,
                "declined_offers": self.declined_offers,
            }

    def write_report(self, path: pathlib.Path | None) -> None:
        if path is None:
            return
        path.parent.mkdir(parents=True, exist_ok=True)
        payload = json.dumps(self.snapshot(), indent=2)
        tmp = path.with_name(f".{path.name}.{threading.get_ident()}.tmp")
        tmp.write_text(payload, encoding="utf-8")
        tmp.replace(path)


def push_to_guest(state: MockLocalSendState, payload: dict[str, Any]) -> dict[str, Any]:
    """Contacts guest Drop (via QEMU hostfwd or loopback) over HTTPS with mTLS cert."""
    target_host = payload.get("host", "127.0.0.1")
    target_port = int(payload["port"])
    action = payload.get("action", "register")
    pin = payload.get("pin")
    pin_qs = f"?pin={urllib.parse.quote(str(pin))}" if pin is not None and str(pin) != "" else ""

    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    ctx.check_hostname = False
    ctx.verify_mode = ssl.CERT_NONE
    ctx.load_cert_chain(certfile=str(state.cert_path), keyfile=str(state.key_path))

    def post_raw(path: str, data: bytes, content_type: str) -> tuple[int, bytes]:
        url = f"https://{target_host}:{target_port}{path}"
        req = urllib.request.Request(
            url,
            data=data,
            headers={"Content-Type": content_type},
            method="POST",
        )
        try:
            with urllib.request.urlopen(req, context=ctx, timeout=10) as resp:
                return resp.status, resp.read()
        except urllib.error.HTTPError as err:
            try:
                err_body = err.read()
            except Exception:
                err_body = b""
            return err.code, err_body

    def post_json(path: str, body: dict[str, Any]) -> tuple[int, dict[str, Any]]:
        status, raw_bytes = post_raw(path, json.dumps(body).encode("utf-8"), "application/json")
        raw = raw_bytes.decode("utf-8", errors="replace").strip()
        try:
            parsed = json.loads(raw) if raw else {}
        except Exception:
            parsed = {"raw": raw}
        return status, parsed

    if action == "register":
        status, data = post_json("/api/localsend/v2/register", state.info_dto())
        return {"ok": status == 200, "status": status, "peer": data}

    if action == "send_text":
        text = str(payload.get("text", "Hello from Mock LocalSend"))
        prep = {
            "info": state.info_dto(),
            "files": {
                "txt1": {
                    "id": "txt1",
                    "fileName": "message.txt",
                    "size": len(text.encode("utf-8")),
                    "fileType": "text/plain",
                    "preview": text,
                }
            },
        }
        status, data = post_json(f"/api/localsend/v2/prepare-upload{pin_qs}", prep)
        return {"ok": status in (200, 204), "status": status, "response": data}

    if action == "send_file":
        files_spec = payload.get("files")
        if not files_spec:
            files_spec = [
                {
                    "id": "f1",
                    "fileName": str(payload.get("fileName", "from_mock.txt")),
                    "content": str(payload.get("content", "RenkuDrop E2E file payload")),
                }
            ]
        files_map: dict[str, dict[str, Any]] = {}
        contents: dict[str, bytes] = {}
        for idx, item in enumerate(files_spec):
            fid = str(item.get("id", f"f{idx + 1}"))
            raw_content = str(item.get("content", "")).encode("utf-8")
            contents[fid] = raw_content
            files_map[fid] = {
                "id": fid,
                "fileName": str(item.get("fileName", f"file_{idx + 1}.txt")),
                "size": len(raw_content),
                "fileType": str(item.get("fileType", "text/plain")),
            }

        prep = {"info": state.info_dto(), "files": files_map}
        status, data = post_json(f"/api/localsend/v2/prepare-upload{pin_qs}", prep)
        if status != 200 or "sessionId" not in data or "files" not in data:
            return {"ok": False, "status": status, "response": data}

        sid = urllib.parse.quote(str(data["sessionId"]))
        uploaded: list[dict[str, Any]] = []
        for fid, raw_content in contents.items():
            tok = urllib.parse.quote(str(data["files"][fid]))
            up_path = f"/api/localsend/v2/upload?sessionId={sid}&fileId={urllib.parse.quote(fid)}&token={tok}"
            up_status, _ = post_raw(up_path, raw_content, "application/octet-stream")
            if up_status != 200:
                return {"ok": False, "status": up_status, "failed_file": fid}
            uploaded.append(
                {
                    "fileId": fid,
                    "bytes": len(raw_content),
                    "sha256": hashlib.sha256(raw_content).hexdigest(),
                }
            )
        return {
            "ok": True,
            "status": 200,
            "bytes": uploaded[0]["bytes"] if uploaded else 0,
            "sha256": uploaded[0]["sha256"] if uploaded else "",
            "uploaded": uploaded,
        }

    if action == "prepare_and_cancel":
        filename = str(payload.get("fileName", "cancelled.txt"))
        content = str(payload.get("content", "should-never-land")).encode("utf-8")
        prep = {
            "info": state.info_dto(),
            "files": {
                "f1": {
                    "id": "f1",
                    "fileName": filename,
                    "size": len(content),
                    "fileType": "text/plain",
                }
            },
        }
        status, data = post_json(f"/api/localsend/v2/prepare-upload{pin_qs}", prep)
        if status != 200 or "sessionId" not in data or "files" not in data:
            return {"ok": False, "status": status, "response": data}
        sid = urllib.parse.quote(str(data["sessionId"]))
        tok = urllib.parse.quote(str(data["files"]["f1"]))
        cancel_status, _ = post_raw(f"/api/localsend/v2/cancel?sessionId={sid}", b"", "application/json")
        # Attempt upload with cancelled token — guest MUST reject with 403
        up_status, _ = post_raw(
            f"/api/localsend/v2/upload?sessionId={sid}&fileId=f1&token={tok}",
            content,
            "application/octet-stream",
        )
        return {
            "ok": cancel_status == 200 and up_status in (400, 403, 404),
            "cancel_status": cancel_status,
            "upload_after_cancel_status": up_status,
        }

    return {"ok": False, "error": f"unknown action {action}"}


def make_handler(state: MockLocalSendState, report_path: pathlib.Path | None):
    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, fmt: str, *args: Any) -> None:
            sys.stderr.write(f"[mock-localsend] {fmt % args}\n")

        def _send_json(self, code: int, obj: Any) -> None:
            raw = json.dumps(obj).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def _read_body(self) -> bytes:
            length = int(self.headers.get("Content-Length", "0"))
            return self.rfile.read(length) if length > 0 else b""

        def do_GET(self) -> None:
            parsed = urllib.parse.urlparse(self.path)
            if parsed.path == "/api/localsend/v2/info":
                self._send_json(200, state.info_dto())
                return
            if parsed.path == "/_mock/report":
                self._send_json(200, state.snapshot())
                return
            self._send_json(404, {"error": "not found"})

        def do_POST(self) -> None:
            parsed = urllib.parse.urlparse(self.path)
            qs = urllib.parse.parse_qs(parsed.query)
            raw = self._read_body()

            if parsed.path == "/_mock/config":
                try:
                    cfg = json.loads(raw.decode("utf-8")) if raw else {}
                except Exception:
                    self._send_json(400, {"error": "invalid json"})
                    return
                with state.lock:
                    if "pin" in cfg:
                        p = cfg["pin"]
                        state.require_pin = str(p) if p not in (None, "") else None
                    if "decline" in cfg:
                        state.decline = bool(cfg["decline"])
                    if cfg.get("reset"):
                        state.sessions.clear()
                        state.registrations.clear()
                        state.uploads.clear()
                        state.text_offers.clear()
                        state.cancellations.clear()
                        state.rejected_pins = 0
                        state.declined_offers = 0
                state.write_report(report_path)
                self._send_json(200, {"ok": True, "require_pin": state.require_pin, "decline": state.decline})
                return

            if parsed.path == "/api/localsend/v2/register":
                try:
                    info = json.loads(raw.decode("utf-8"))
                except Exception:
                    self._send_json(400, {"error": "invalid json"})
                    return
                with state.lock:
                    state.registrations.append(info)
                state.write_report(report_path)
                self._send_json(200, state.info_dto())
                return

            if parsed.path == "/api/localsend/v2/prepare-upload":
                try:
                    body = json.loads(raw.decode("utf-8"))
                except Exception:
                    self._send_json(400, {"error": "invalid json"})
                    return
                with state.lock:
                    req_pin = state.require_pin
                    decline = state.decline
                if req_pin is not None:
                    got_pin = qs.get("pin", [""])[0]
                    if got_pin != req_pin:
                        with state.lock:
                            state.rejected_pins += 1
                        state.write_report(report_path)
                        self._send_json(401, {"message": "Invalid PIN"})
                        return
                if decline:
                    with state.lock:
                        state.declined_offers += 1
                    state.write_report(report_path)
                    self._send_json(403, {"message": "Declined by mock user"})
                    return

                info = body.get("info", {})
                files = body.get("files", {})
                if not info.get("alias") or not info.get("port") or not info.get("protocol"):
                    self._send_json(400, {"error": "missing info fields (alias/port/protocol)"})
                    return
                if not isinstance(files, dict) or not files:
                    self._send_json(400, {"error": "empty files map"})
                    return

                sid = secrets.token_hex(8)
                tokens: dict[str, str] = {}
                all_preview_only = True
                for fid, meta in files.items():
                    if meta.get("preview") and meta.get("fileType", "").startswith("text/"):
                        with state.lock:
                            state.text_offers.append(
                                {
                                    "sender": info.get("alias"),
                                    "fileId": fid,
                                    "preview": meta["preview"],
                                }
                            )
                    else:
                        all_preview_only = False
                        tokens[fid] = secrets.token_hex(8)

                if all_preview_only:
                    state.write_report(report_path)
                    self.send_response(204)
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    return

                with state.lock:
                    state.sessions[sid] = {"files": files, "tokens": tokens}
                state.write_report(report_path)
                self._send_json(200, {"sessionId": sid, "files": tokens})
                return

            if parsed.path == "/api/localsend/v2/upload":
                sid = qs.get("sessionId", [""])[0]
                fid = qs.get("fileId", [""])[0]
                tok = qs.get("token", [""])[0]
                with state.lock:
                    sess = state.sessions.get(sid)
                    expected = sess["tokens"].get(fid) if sess else None
                    meta = sess["files"].get(fid, {}) if sess else {}
                if not expected or expected != tok:
                    self._send_json(403, {"error": "invalid token"})
                    return
                safe_name = pathlib.Path(str(meta.get("fileName", f"{fid}.bin"))).name
                dest = state.out_dir / f"{sid}_{safe_name}"
                dest.write_bytes(raw)
                digest = hashlib.sha256(raw).hexdigest()
                with state.lock:
                    state.uploads.append(
                        {
                            "sessionId": sid,
                            "fileId": fid,
                            "fileName": safe_name,
                            "bytes": len(raw),
                            "sha256": digest,
                        }
                    )
                state.write_report(report_path)
                self._send_json(200, {"ok": True})
                return

            if parsed.path == "/api/localsend/v2/cancel":
                sid = qs.get("sessionId", [""])[0]
                with state.lock:
                    state.sessions.pop(sid, None)
                    state.cancellations.append(sid)
                state.write_report(report_path)
                self._send_json(200, {"ok": True})
                return

            if parsed.path == "/_mock/push-to-guest":
                try:
                    payload = json.loads(raw.decode("utf-8"))
                    res = push_to_guest(state, payload)
                except Exception as exc:
                    self._send_json(500, {"ok": False, "error": str(exc)})
                    return
                state.write_report(report_path)
                # Always return HTTP 200 with structured JSON so guest tests can inspect res["status"] (401/403/429)
                self._send_json(200, res)
                return

            self._send_json(404, {"error": "not found"})

    return Handler


def start_server(
    bind: str,
    port: int,
    alias: str,
    out_dir: pathlib.Path,
    report_path: pathlib.Path | None,
) -> tuple[http.server.ThreadingHTTPServer, MockLocalSendState, tempfile.TemporaryDirectory]:
    cert_tmp = tempfile.TemporaryDirectory(prefix="mock_localsend_")
    cert_path, key_path, fp = generate_self_signed_p256(pathlib.Path(cert_tmp.name))
    httpd = http.server.ThreadingHTTPServer((bind, port), http.server.BaseHTTPRequestHandler)
    actual_port = httpd.server_address[1]
    state = MockLocalSendState(alias, actual_port, fp, out_dir, cert_path, key_path)
    httpd.RequestHandlerClass = make_handler(state, report_path)

    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(certfile=str(cert_path), keyfile=str(key_path))
    ctx.verify_mode = ssl.CERT_NONE
    httpd.socket = ctx.wrap_socket(httpd.socket, server_side=True)
    state.write_report(report_path)
    return httpd, state, cert_tmp


def main() -> int:
    ap = argparse.ArgumentParser(description="Mock LocalSend v2 HTTPS+mTLS peer")
    ap.add_argument("--bind", default="0.0.0.0")
    ap.add_argument("--port", type=int, default=15317)
    ap.add_argument("--alias", default="Mock iPhone")
    ap.add_argument("--out-dir", type=pathlib.Path, required=True)
    ap.add_argument("--report", type=pathlib.Path, default=None)
    args = ap.parse_args()

    httpd, state, cert_tmp = start_server(args.bind, args.port, args.alias, args.out_dir, args.report)
    sys.stdout.write(
        json.dumps({"port": state.port, "fingerprint": state.fingerprint, "alias": state.alias}) + "\n"
    )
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
        cert_tmp.cleanup()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
