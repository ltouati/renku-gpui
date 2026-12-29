#!/usr/bin/env python3
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
"""Mock mDNS / DNS-SD UDP responder for RenkuMdns, RenkuCast, and RenkuAirPrint E2E tests.

Answers standard RFC 6762/6763 PTR, SRV, TXT, and A queries over unicast UDP
(works seamlessly across QEMU SLIRP 10.0.2.2:<port> without requiring host root
or multicast bridge configuration) and records incoming QR=1 announcements and
TTL=0 goodbye packets in its JSON report.
"""

from __future__ import annotations

import argparse
import json
import pathlib
import signal
import socket
import struct
import sys
import threading
from typing import Any

QTYPE_A = 1
QTYPE_PTR = 12
QTYPE_TXT = 16
QTYPE_SRV = 33
QTYPE_ANY = 255


def encode_dns_name(name: str) -> bytes:
    out = bytearray()
    for label in name.rstrip(".").split("."):
        b = label.encode("utf-8")
        out.append(len(b))
        out.extend(b)
    out.append(0)
    return bytes(out)


def decode_dns_name(pkt: bytes, offset: int) -> tuple[str, int]:
    labels: list[str] = []
    jumped = False
    orig_next = offset
    seen: set[int] = set()
    while offset < len(pkt):
        if offset in seen:
            break
        seen.add(offset)
        length = pkt[offset]
        if length == 0:
            if not jumped:
                orig_next = offset + 1
            break
        if (length & 0xC0) == 0xC0:
            if offset + 1 >= len(pkt):
                break
            ptr = ((length & 0x3F) << 8) | pkt[offset + 1]
            if not jumped:
                orig_next = offset + 2
                jumped = True
            offset = ptr
            continue
        offset += 1
        labels.append(pkt[offset : offset + length].decode("utf-8", errors="replace"))
        offset += length
    return ".".join(labels), orig_next


def build_dns_query(name: str, qtype: int, txid: int = 0) -> bytes:
    header = struct.pack(">HHHHHH", txid, 0x0000, 1, 0, 0, 0)
    return header + encode_dns_name(name) + struct.pack(">HH", qtype, 1)


def _rr(name: str, rtype: int, rdata: bytes, ttl: int = 120) -> bytes:
    return encode_dns_name(name) + struct.pack(">HHIH", rtype, 1, ttl, len(rdata)) + rdata


def encode_txt(items: list[str]) -> bytes:
    out = bytearray()
    for s in items:
        b = s.encode("utf-8")
        out.append(len(b))
        out.extend(b)
    return bytes(out) or b"\x00"


class MockMdnsResponder:
    def __init__(
        self,
        bind: str,
        port: int,
        target_ip: str,
        services: list[dict[str, Any]],
        report_path: pathlib.Path | None,
    ):
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.sock.bind((bind, port))
        self.sock.settimeout(0.5)
        self.port = self.sock.getsockname()[1]
        self.target_ip = target_ip
        self.services = services
        self.report_path = report_path
        self.stop_event = threading.Event()
        self.queries: list[dict[str, Any]] = []
        self.announcements: list[dict[str, Any]] = []
        self.goodbyes: list[dict[str, Any]] = []
        self._write_report()

    def _write_report(self) -> None:
        if self.report_path is None:
            return
        self.report_path.parent.mkdir(parents=True, exist_ok=True)
        tmp = self.report_path.with_suffix(".tmp")
        tmp.write_text(
            json.dumps(
                {
                    "port": self.port,
                    "queries": list(self.queries),
                    "announcements": list(self.announcements),
                    "goodbyes": list(self.goodbyes),
                    "services": self.services,
                },
                indent=2,
            ),
            encoding="utf-8",
        )
        tmp.replace(self.report_path)

    def _record_response_packet(self, pkt: bytes, qdcount: int, ancount: int) -> None:
        offset = 12
        for _ in range(qdcount):
            _, offset = decode_dns_name(pkt, offset)
            offset += 4
        for _ in range(ancount):
            if offset >= len(pkt):
                break
            name, offset = decode_dns_name(pkt, offset)
            if offset + 10 > len(pkt):
                break
            rtype, _rclass, ttl, rdlen = struct.unpack(">HHIH", pkt[offset : offset + 10])
            offset += 10 + rdlen
            entry = {"name": name, "rtype": rtype, "ttl": ttl}
            if ttl == 0:
                self.goodbyes.append(entry)
            else:
                self.announcements.append(entry)
        self._write_report()

    def build_response(self, pkt: bytes) -> bytes | None:
        if len(pkt) < 12:
            return None
        txid, flags, qdcount, ancount, _ns, _ar = struct.unpack(">HHHHHH", pkt[:12])
        if (flags & 0x8000) != 0:
            if ancount > 0:
                self._record_response_packet(pkt, qdcount, ancount)
            return None
        if qdcount == 0:
            return None
        offset = 12
        answers = bytearray()
        ans_count = 0
        for _ in range(qdcount):
            qname, offset = decode_dns_name(pkt, offset)
            if offset + 4 > len(pkt):
                break
            qtype, _qclass = struct.unpack(">HH", pkt[offset : offset + 4])
            offset += 4
            self.queries.append({"name": qname, "qtype": qtype})
            ql = qname.lower().rstrip(".")
            for svc in self.services:
                stype = svc["type"].lower().rstrip(".")
                instance = f"{svc['instance']}.{stype}"
                host = svc["host"].lower().rstrip(".")
                if ql == stype and qtype in (QTYPE_PTR, QTYPE_ANY):
                    answers.extend(_rr(stype, QTYPE_PTR, encode_dns_name(instance)))
                    ans_count += 1
                    srv_rdata = struct.pack(">HHH", 0, 0, int(svc["port"])) + encode_dns_name(host)
                    answers.extend(_rr(instance, QTYPE_SRV, srv_rdata))
                    answers.extend(_rr(instance, QTYPE_TXT, encode_txt(svc.get("txt", []))))
                    answers.extend(_rr(host, QTYPE_A, socket.inet_aton(self.target_ip)))
                    ans_count += 3
                elif ql == instance.lower() and qtype in (QTYPE_SRV, QTYPE_TXT, QTYPE_ANY):
                    if qtype in (QTYPE_SRV, QTYPE_ANY):
                        srv_rdata = struct.pack(">HHH", 0, 0, int(svc["port"])) + encode_dns_name(host)
                        answers.extend(_rr(instance, QTYPE_SRV, srv_rdata))
                        ans_count += 1
                    if qtype in (QTYPE_TXT, QTYPE_ANY):
                        answers.extend(_rr(instance, QTYPE_TXT, encode_txt(svc.get("txt", []))))
                        ans_count += 1
                elif ql == host and qtype in (QTYPE_A, QTYPE_ANY):
                    answers.extend(_rr(host, QTYPE_A, socket.inet_aton(self.target_ip)))
                    ans_count += 1
        self._write_report()
        if ans_count == 0:
            return None
        hdr = struct.pack(">HHHHHH", txid, 0x8400, 0, ans_count, 0, 0)
        return hdr + bytes(answers)

    def serve_forever(self) -> None:
        while not self.stop_event.is_set():
            try:
                pkt, addr = self.sock.recvfrom(4096)
            except socket.timeout:
                continue
            except OSError:
                break
            resp = self.build_response(pkt)
            if resp:
                self.sock.sendto(resp, addr)

    def close(self) -> None:
        self.stop_event.set()
        self.sock.close()
        self._write_report()


def default_services(
    airplay_port: int, ipp_port: int, localsend_port: int, castv2_port: int = 18009
) -> list[dict[str, Any]]:
    return [
        {
            "instance": "Mock Apple TV",
            "type": "_airplay._tcp.local",
            "host": "mock-appletv.local",
            "port": airplay_port,
            "txt": ["deviceid=AA:BB:CC:DD:EE:01", "features=0x5A7FFFF7", "model=AppleTV5,3"],
        },
        {
            "instance": "Mock Chromecast",
            "type": "_googlecast._tcp.local",
            "host": "mock-chromecast.local",
            "port": castv2_port,
            "txt": ["id=mockcast01", "md=Chromecast", "fn=Mock Chromecast"],
        },
        {
            "instance": "Mock AirPrint Laser",
            "type": "_ipp._tcp.local",
            "host": "mock-printer.local",
            "port": ipp_port,
            "txt": [
                "txtvers=1",
                "ty=Mock AirPrint Laser",
                "uuid=11111111-2222-3333-4444-555555555555",
                "rp=ipp/print",
                "color=T",
                "duplex=T",
                "pdl=application/pdf,image/urf,image/pwg-raster",
                "URF=V1.4,CP1,W8,SRGB24,RS300",
            ],
        },
        {
            "instance": "Mock iPhone",
            "type": "_localsend._tcp.local",
            "host": "mock-iphone.local",
            "port": localsend_port,
            "txt": ["alias=Mock iPhone", "protocol=https"],
        },
    ]


def main() -> int:
    ap = argparse.ArgumentParser(description="Mock mDNS/DNS-SD UDP responder")
    ap.add_argument("--bind", default="0.0.0.0")
    ap.add_argument("--port", type=int, default=15353)
    ap.add_argument("--target-ip", default="10.0.2.2")
    ap.add_argument("--airplay-port", type=int, default=17000)
    ap.add_argument("--castv2-port", type=int, default=18009)
    ap.add_argument("--ipp-port", type=int, default=16310)
    ap.add_argument("--localsend-port", type=int, default=15317)
    ap.add_argument("--report", type=pathlib.Path, default=None)
    args = ap.parse_args()

    svcs = default_services(args.airplay_port, args.ipp_port, args.localsend_port, args.castv2_port)
    resp = MockMdnsResponder(args.bind, args.port, args.target_ip, svcs, args.report)
    sys.stdout.write(json.dumps({"port": resp.port, "target_ip": args.target_ip}) + "\n")
    sys.stdout.flush()

    def _stop(*_a: Any) -> None:
        resp.stop_event.set()

    signal.signal(signal.SIGTERM, _stop)
    signal.signal(signal.SIGINT, _stop)
    try:
        resp.serve_forever()
    finally:
        resp.close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
