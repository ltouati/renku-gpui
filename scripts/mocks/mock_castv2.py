#!/usr/bin/env python3
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
"""Mock Google Cast v2 (CASTV2 over TLS) receiver for RenkuCast QEMU E2E tests.

Pure-stdlib + OpenSSL mock implementing CASTV2 length-prefixed Protobuf framing:
  - CONNECT / CLOSE (`urn:x-cast:com.google.cast.tp.connection`)
  - PING -> PONG    (`urn:x-cast:com.google.cast.tp.heartbeat`)
  - GET_STATUS / LAUNCH / SET_VOLUME / STOP (`urn:x-cast:com.google.cast.receiver`)
  - LOAD -> MEDIA_STATUS (PLAYING)          (`urn:x-cast:com.google.cast.media`)
  - Companion HTTP GET /_mock/report server for live guest verification
"""

from __future__ import annotations

import argparse
import http.server
import json
import pathlib
import signal
import socket
import socketserver
import ssl
import struct
import subprocess
import sys
import tempfile
import threading
from typing import Any

NS_CONNECTION = "urn:x-cast:com.google.cast.tp.connection"
NS_HEARTBEAT = "urn:x-cast:com.google.cast.tp.heartbeat"
NS_RECEIVER = "urn:x-cast:com.google.cast.receiver"
NS_MEDIA = "urn:x-cast:com.google.cast.media"


def _encode_varint(v: int) -> bytes:
    out = bytearray()
    while True:
        b = v & 0x7F
        v >>= 7
        if v:
            b |= 0x80
        out.append(b)
        if not v:
            break
    return bytes(out)


def _decode_varint(buf: bytes, pos: int) -> tuple[int, int]:
    val = 0
    shift = 0
    for _ in range(10):
        if pos >= len(buf):
            raise ValueError("truncated varint")
        b = buf[pos]
        pos += 1
        val |= (b & 0x7F) << shift
        if (b & 0x80) == 0:
            return val, pos
        shift += 7
    raise ValueError("varint too long")


def encode_cast_message(source_id: str, dest_id: str, namespace: str, payload_utf8: str) -> bytes:
    body = bytearray()
    # Field 1: protocol_version = 0 (CASTV2_1_0)
    body.extend(b"\x08\x00")
    for field_num, text in ((2, source_id), (3, dest_id), (4, namespace)):
        raw = text.encode("utf-8")
        body.append((field_num << 3) | 2)
        body.extend(_encode_varint(len(raw)))
        body.extend(raw)
    # Field 5: payload_type = 0 (STRING)
    body.extend(b"\x28\x00")
    raw_p = payload_utf8.encode("utf-8")
    body.append((6 << 3) | 2)
    body.extend(_encode_varint(len(raw_p)))
    body.extend(raw_p)
    return struct.pack(">I", len(body)) + bytes(body)


def decode_cast_message(body: bytes) -> dict[str, Any]:
    pos = 0
    msg: dict[str, Any] = {
        "protocol_version": 0,
        "source_id": "",
        "destination_id": "",
        "namespace": "",
        "payload_utf8": "",
    }
    while pos < len(body):
        tag, pos = _decode_varint(body, pos)
        fnum = tag >> 3
        wtype = tag & 0x07
        if wtype == 0:
            val, pos = _decode_varint(body, pos)
            if fnum == 1:
                msg["protocol_version"] = val
        elif wtype == 2:
            slen, pos = _decode_varint(body, pos)
            chunk = body[pos : pos + slen]
            pos += slen
            if fnum == 2:
                msg["source_id"] = chunk.decode("utf-8", errors="replace")
            elif fnum == 3:
                msg["destination_id"] = chunk.decode("utf-8", errors="replace")
            elif fnum == 4:
                msg["namespace"] = chunk.decode("utf-8", errors="replace")
            elif fnum == 6:
                msg["payload_utf8"] = chunk.decode("utf-8", errors="replace")
        else:
            raise ValueError(f"unsupported wire type {wtype}")
    return msg


def _recv_exact(sock: socket.socket, n: int) -> bytes | None:
    buf = bytearray()
    while len(buf) < n:
        chunk = sock.recv(n - len(buf))
        if not chunk:
            return None
        buf.extend(chunk)
    return bytes(buf)


def generate_self_signed_p256(cert_dir: pathlib.Path) -> tuple[pathlib.Path, pathlib.Path]:
    cert_path = cert_dir / "mock_castv2.crt"
    key_path = cert_dir / "mock_castv2.key"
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
            "/CN=MockChromecast",
        ],
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    return cert_path, key_path


class MockCastV2State:
    def __init__(self, name: str, port: int, report_port: int):
        self.lock = threading.Lock()
        self.name = name
        self.port = port
        self.report_port = report_port
        self.pings: int = 0
        self.status_queries: int = 0
        self.launches: list[str] = []
        self.loads: list[dict[str, Any]] = []
        self.volumes: list[float] = []
        self.stops: int = 0
        self.active_app: dict[str, Any] | None = None

    def snapshot(self) -> dict[str, Any]:
        with self.lock:
            return {
                "name": self.name,
                "port": self.port,
                "report_port": self.report_port,
                "pings": self.pings,
                "status_queries": self.status_queries,
                "launches": list(self.launches),
                "loads": list(self.loads),
                "volumes": list(self.volumes),
                "stops": self.stops,
            }

    def write_report(self, path: pathlib.Path | None) -> None:
        if path is None:
            return
        path.parent.mkdir(parents=True, exist_ok=True)
        payload = json.dumps(self.snapshot(), indent=2)
        tmp = path.with_name(f".{path.name}.{threading.get_ident()}.tmp")
        tmp.write_text(payload, encoding="utf-8")
        tmp.replace(path)


class ReusableThreadingTCPServer(socketserver.ThreadingTCPServer):
    allow_reuse_address = True


def make_cast_handler(state: MockCastV2State, report_path: pathlib.Path | None):
    class Handler(socketserver.BaseRequestHandler):
        def handle(self) -> None:
            self.request.settimeout(15.0)
            while True:
                try:
                    hdr = _recv_exact(self.request, 4)
                    if hdr is None:
                        break
                    length = struct.unpack(">I", hdr)[0]
                    if length == 0 or length > 64 * 1024:
                        break
                    body = _recv_exact(self.request, length)
                    if body is None:
                        break
                    msg = decode_cast_message(body)
                except (socket.timeout, OSError, ValueError):
                    break

                ns = msg["namespace"]
                src = msg["source_id"]
                dst = msg["destination_id"]
                try:
                    payload = json.loads(msg["payload_utf8"]) if msg["payload_utf8"] else {}
                except Exception:
                    payload = {}
                mtype = payload.get("type", "")
                req_id = payload.get("requestId", 0)

                if ns == NS_HEARTBEAT and mtype == "PING":
                    with state.lock:
                        state.pings += 1
                    state.write_report(report_path)
                    self.request.sendall(
                        encode_cast_message(dst, src, NS_HEARTBEAT, json.dumps({"type": "PONG"}, separators=(",", ":")))
                    )
                elif ns == NS_RECEIVER and mtype == "GET_STATUS":
                    with state.lock:
                        state.status_queries += 1
                        apps = [state.active_app] if state.active_app else []
                    state.write_report(report_path)
                    resp = {
                        "type": "RECEIVER_STATUS",
                        "requestId": req_id,
                        "status": {
                            "applications": apps,
                            "volume": {"level": 0.8, "muted": False},
                        },
                    }
                    self.request.sendall(
                        encode_cast_message("receiver-0", src, NS_RECEIVER, json.dumps(resp, separators=(",", ":")))
                    )
                elif ns == NS_RECEIVER and mtype == "LAUNCH":
                    app_id = str(payload.get("appId", "CC1AD845"))
                    app_obj = {
                        "appId": app_id,
                        "displayName": "Default Media Receiver",
                        "sessionId": "mock-cast-session-1",
                        "transportId": "mock-cast-transport-1",
                        "statusText": "Ready To Cast",
                    }
                    with state.lock:
                        state.launches.append(app_id)
                        state.active_app = app_obj
                    state.write_report(report_path)
                    resp = {
                        "type": "RECEIVER_STATUS",
                        "requestId": req_id,
                        "status": {"applications": [app_obj]},
                    }
                    self.request.sendall(
                        encode_cast_message("receiver-0", src, NS_RECEIVER, json.dumps(resp, separators=(",", ":")))
                    )
                elif ns == NS_RECEIVER and mtype == "SET_VOLUME":
                    vol = payload.get("volume", {}).get("level")
                    if vol is not None:
                        with state.lock:
                            state.volumes.append(float(vol))
                        state.write_report(report_path)
                    resp = {
                        "type": "RECEIVER_STATUS",
                        "requestId": req_id,
                        "status": {"volume": {"level": vol if vol is not None else 0.8, "muted": False}},
                    }
                    self.request.sendall(
                        encode_cast_message("receiver-0", src, NS_RECEIVER, json.dumps(resp, separators=(",", ":")))
                    )
                elif ns == NS_RECEIVER and mtype == "STOP":
                    with state.lock:
                        state.stops += 1
                        state.active_app = None
                    state.write_report(report_path)
                    resp = {
                        "type": "RECEIVER_STATUS",
                        "requestId": req_id,
                        "status": {"applications": []},
                    }
                    self.request.sendall(
                        encode_cast_message("receiver-0", src, NS_RECEIVER, json.dumps(resp, separators=(",", ":")))
                    )
                elif ns == NS_MEDIA and mtype == "LOAD":
                    media = payload.get("media", {})
                    with state.lock:
                        state.loads.append(
                            {
                                "contentId": media.get("contentId", ""),
                                "contentType": media.get("contentType", ""),
                            }
                        )
                    state.write_report(report_path)
                    resp = {
                        "type": "MEDIA_STATUS",
                        "requestId": req_id,
                        "status": [
                            {
                                "mediaSessionId": 1,
                                "playerState": "PLAYING",
                                "media": media,
                            }
                        ],
                    }
                    self.request.sendall(
                        encode_cast_message(dst, src, NS_MEDIA, json.dumps(resp, separators=(",", ":")))
                    )

    return Handler


def start_server(
    bind: str, port: int, name: str, report_path: pathlib.Path | None
) -> tuple[ReusableThreadingTCPServer, http.server.ThreadingHTTPServer, MockCastV2State, tempfile.TemporaryDirectory]:
    cert_tmp = tempfile.TemporaryDirectory(prefix="mock_castv2_")
    cert_path, key_path = generate_self_signed_p256(pathlib.Path(cert_tmp.name))

    cast_srv = ReusableThreadingTCPServer((bind, port), socketserver.BaseRequestHandler)
    actual_port = cast_srv.server_address[1]

    rep_srv = http.server.ThreadingHTTPServer((bind, 0), http.server.BaseHTTPRequestHandler)
    rep_port = rep_srv.server_address[1]

    state = MockCastV2State(name, actual_port, rep_port)
    cast_srv.RequestHandlerClass = make_cast_handler(state, report_path)

    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(certfile=str(cert_path), keyfile=str(key_path))
    cast_srv.socket = ctx.wrap_socket(cast_srv.socket, server_side=True)

    class ReportHandler(http.server.BaseHTTPRequestHandler):
        def log_message(self, fmt: str, *args: Any) -> None:
            sys.stderr.write(f"[mock-castv2-http] {fmt % args}\n")

        def do_GET(self) -> None:
            raw = json.dumps(state.snapshot()).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

    rep_srv.RequestHandlerClass = ReportHandler
    state.write_report(report_path)
    return cast_srv, rep_srv, state, cert_tmp


def main() -> int:
    ap = argparse.ArgumentParser(description="Mock Google Cast v2 TLS receiver")
    ap.add_argument("--bind", default="0.0.0.0")
    ap.add_argument("--port", type=int, default=18009)
    ap.add_argument("--name", default="Mock Chromecast")
    ap.add_argument("--report", type=pathlib.Path, default=None)
    args = ap.parse_args()

    cast_srv, rep_srv, state, cert_tmp = start_server(args.bind, args.port, args.name, args.report)
    rep_thread = threading.Thread(target=rep_srv.serve_forever, daemon=True)
    rep_thread.start()

    sys.stdout.write(
        json.dumps({"port": state.port, "report_port": state.report_port, "name": state.name}) + "\n"
    )
    sys.stdout.flush()

    def _stop(*_a: Any) -> None:
        threading.Thread(target=cast_srv.shutdown, daemon=True).start()
        threading.Thread(target=rep_srv.shutdown, daemon=True).start()

    signal.signal(signal.SIGTERM, _stop)
    signal.signal(signal.SIGINT, _stop)
    try:
        cast_srv.serve_forever()
    finally:
        state.write_report(args.report)
        cast_srv.server_close()
        rep_srv.server_close()
        cert_tmp.cleanup()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
