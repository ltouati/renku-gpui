#!/usr/bin/env python3
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
"""Mock AirPlay / RAOP HTTP+RTSP receiver for RenkuCast QEMU E2E tests.

Handles both HTTP (`/info`, `/pair-setup`, `/pair-verify`, `/_mock/report`) and
RTSP (`OPTIONS`, `ANNOUNCE`, `SETUP`, `RECORD`, `TEARDOWN`) on the same TCP port,
just like an Apple TV receiver.
"""

from __future__ import annotations

import argparse
import json
import pathlib
import plistlib
import signal
import socket
import socketserver
import sys
import threading
from typing import Any


class MockAirPlayState:
    def __init__(self, name: str, port: int, require_pin: str | None = "4242"):
        self.lock = threading.Lock()
        self.name = name
        self.port = port
        self.require_pin = require_pin
        self.requests: list[dict[str, Any]] = []
        self.pair_setup_attempts: int = 0
        self.rtsp_methods: list[str] = []

    def info_plist(self) -> bytes:
        return plistlib.dumps(
            {
                "deviceid": "AA:BB:CC:DD:EE:01",
                "features": 0x5A7FFFF7,
                "model": "AppleTV5,3",
                "name": self.name,
                "pi": "11111111-2222-3333-4444-555555555555",
                "pk": b"\x01" * 32,
                "srcvers": "366.0",
                "statusFlags": 0x44,
                "vv": 2,
            },
            fmt=plistlib.FMT_BINARY,
        )

    def snapshot(self) -> dict[str, Any]:
        with self.lock:
            return {
                "name": self.name,
                "port": self.port,
                "require_pin": self.require_pin,
                "pair_setup_attempts": self.pair_setup_attempts,
                "rtsp_methods": list(self.rtsp_methods),
                "requests": list(self.requests),
            }

    def write_report(self, path: pathlib.Path | None) -> None:
        if path is None:
            return
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(self.snapshot(), indent=2), encoding="utf-8")


def _read_message(conn: socket.socket) -> tuple[str, dict[str, str], bytes] | None:
    buf = bytearray()
    while b"\r\n\r\n" not in buf:
        chunk = conn.recv(4096)
        if not chunk:
            return None
        buf.extend(chunk)
        if len(buf) > 64 * 1024:
            return None
    head, rest = buf.split(b"\r\n\r\n", 1)
    lines = head.decode("iso-8859-1", errors="replace").split("\r\n")
    request_line = lines[0]
    headers: dict[str, str] = {}
    for line in lines[1:]:
        if ":" in line:
            k, v = line.split(":", 1)
            headers[k.strip().lower()] = v.strip()
    cl = int(headers.get("content-length", "0"))
    body = bytearray(rest)
    while len(body) < cl:
        chunk = conn.recv(min(65536, cl - len(body)))
        if not chunk:
            break
        body.extend(chunk)
    return request_line, headers, bytes(body[:cl])


def make_handler(state: MockAirPlayState, report_path: pathlib.Path | None):
    class Handler(socketserver.BaseRequestHandler):
        def handle(self) -> None:
            self.request.settimeout(5.0)
            while True:
                try:
                    msg = _read_message(self.request)
                except socket.timeout:
                    break
                except OSError:
                    break
                if msg is None:
                    break
                req_line, headers, body = msg
                parts = req_line.split()
                if len(parts) < 3:
                    break
                method, path, proto = parts[0], parts[1], parts[2]
                cseq = headers.get("cseq", "1")
                with state.lock:
                    state.requests.append({"method": method, "path": path, "proto": proto, "body_len": len(body)})

                if proto.startswith("RTSP/"):
                    with state.lock:
                        state.rtsp_methods.append(method)
                    state.write_report(report_path)
                    if method == "GET" and path == "/info":
                        payload = state.info_plist()
                        resp = (
                            f"RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\n"
                            f"Content-Type: application/x-apple-binary-plist\r\n"
                            f"Content-Length: {len(payload)}\r\n\r\n"
                        ).encode("ascii") + payload
                    elif method == "POST" and path == "/pair-setup":
                        with state.lock:
                            state.pair_setup_attempts += 1
                        state.write_report(report_path)
                        # Return TLV8 M2 error (authentication failed) on wrong PIN/proof
                        tlv = b"\x06\x01\x02\x07\x01\x02"
                        resp = (
                            f"RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\n"
                            f"Content-Type: application/octet-stream\r\n"
                            f"Content-Length: {len(tlv)}\r\n\r\n"
                        ).encode("ascii") + tlv
                    else:
                        extra = "Public: ANNOUNCE, SETUP, RECORD, PAUSE, FLUSH, TEARDOWN, OPTIONS, GET_PARAMETER, SET_PARAMETER\r\n"
                        resp = f"RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\n{extra}Content-Length: 0\r\n\r\n".encode("ascii")
                    self.request.sendall(resp)
                    if method == "TEARDOWN":
                        break
                    continue

                # HTTP path
                if method == "GET" and path == "/info":
                    payload = state.info_plist()
                    resp = (
                        f"HTTP/1.1 200 OK\r\nContent-Type: application/x-apple-binary-plist\r\n"
                        f"Content-Length: {len(payload)}\r\n\r\n"
                    ).encode("ascii") + payload
                    self.request.sendall(resp)
                    state.write_report(report_path)
                elif method == "GET" and path == "/_mock/report":
                    payload = json.dumps(state.snapshot()).encode("utf-8")
                    resp = (
                        f"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n"
                        f"Content-Length: {len(payload)}\r\nConnection: close\r\n\r\n"
                    ).encode("ascii") + payload
                    self.request.sendall(resp)
                    break
                elif method == "POST" and path == "/pair-setup":
                    with state.lock:
                        state.pair_setup_attempts += 1
                    state.write_report(report_path)
                    # Reject invalid PIN / M1-M3 cleanly with TLV8 kTLVError_Authentication (0x02)
                    tlv = b"\x06\x01\x02\x07\x01\x02"
                    resp = (
                        f"HTTP/1.1 403 Forbidden\r\nContent-Type: application/octet-stream\r\n"
                        f"Content-Length: {len(tlv)}\r\n\r\n"
                    ).encode("ascii") + tlv
                    self.request.sendall(resp)
                elif method == "POST" and path == "/pair-pin-start":
                    state.write_report(report_path)
                    self.request.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                else:
                    self.request.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                    state.write_report(report_path)

    return Handler


class ReusableThreadingTCPServer(socketserver.ThreadingTCPServer):
    allow_reuse_address = True


def start_server(
    bind: str, port: int, name: str, report_path: pathlib.Path | None
) -> tuple[ReusableThreadingTCPServer, MockAirPlayState]:
    srv = ReusableThreadingTCPServer((bind, port), socketserver.BaseRequestHandler)
    actual_port = srv.server_address[1]
    state = MockAirPlayState(name, actual_port)
    srv.RequestHandlerClass = make_handler(state, report_path)
    state.write_report(report_path)
    return srv, state


def main() -> int:
    ap = argparse.ArgumentParser(description="Mock AirPlay/RAOP receiver")
    ap.add_argument("--bind", default="0.0.0.0")
    ap.add_argument("--port", type=int, default=17000)
    ap.add_argument("--name", default="Mock Apple TV")
    ap.add_argument("--report", type=pathlib.Path, default=None)
    args = ap.parse_args()

    srv, state = start_server(args.bind, args.port, args.name, args.report)
    sys.stdout.write(json.dumps({"port": state.port, "name": state.name}) + "\n")
    sys.stdout.flush()

    def _stop(*_a: Any) -> None:
        threading.Thread(target=srv.shutdown, daemon=True).start()

    signal.signal(signal.SIGTERM, _stop)
    signal.signal(signal.SIGINT, _stop)
    try:
        srv.serve_forever()
    finally:
        state.write_report(args.report)
        srv.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
