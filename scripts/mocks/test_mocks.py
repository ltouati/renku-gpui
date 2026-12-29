#!/usr/bin/env python3
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
"""Unit & loopback integration tests for all RenkuOS QEMU E2E host service mocks."""

from __future__ import annotations

import hashlib
import json
import pathlib
import plistlib
import socket
import ssl
import struct
import tempfile
import threading
import unittest
import urllib.error
import urllib.request

import mock_airplay
import mock_ipp_printer
import mock_localsend
import mock_mdns_peer


def _unverified_ssl_ctx() -> ssl.SSLContext:
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    ctx.check_hostname = False
    ctx.verify_mode = ssl.CERT_NONE
    return ctx


class MockServiceTests(unittest.TestCase):
    def test_localsend_https_prepare_upload_and_text(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "uploads"
            report = pathlib.Path(td) / "report.json"
            httpd, state, cert_tmp = mock_localsend.start_server("127.0.0.1", 0, "Mock iPhone", out_dir, report)
            t = threading.Thread(target=httpd.serve_forever, daemon=True)
            t.start()
            try:
                base = f"https://127.0.0.1:{state.port}"
                ctx = _unverified_ssl_ctx()

                # 1. GET /info
                with urllib.request.urlopen(f"{base}/api/localsend/v2/info", context=ctx) as r:
                    info = json.loads(r.read())
                self.assertEqual(info["alias"], "Mock iPhone")
                self.assertEqual(info["fingerprint"], state.fingerprint)

                # 2. POST /prepare-upload + /upload
                payload = b"Hello RenkuDrop E2E!"
                prep_body = json.dumps(
                    {
                        "info": {
                            "alias": "RenkuOS",
                            "version": "2.1",
                            "fingerprint": "ABCD1234",
                            "port": 53317,
                            "protocol": "https",
                        },
                        "files": {
                            "f1": {
                                "id": "f1",
                                "fileName": "hello.txt",
                                "size": len(payload),
                                "fileType": "text/plain",
                            }
                        },
                    }
                ).encode("utf-8")
                req = urllib.request.Request(
                    f"{base}/api/localsend/v2/prepare-upload",
                    data=prep_body,
                    headers={"Content-Type": "application/json"},
                    method="POST",
                )
                with urllib.request.urlopen(req, context=ctx) as r:
                    prep_resp = json.loads(r.read())
                sid = prep_resp["sessionId"]
                tok = prep_resp["files"]["f1"]

                up_req = urllib.request.Request(
                    f"{base}/api/localsend/v2/upload?sessionId={sid}&fileId=f1&token={tok}",
                    data=payload,
                    headers={"Content-Type": "application/octet-stream"},
                    method="POST",
                )
                with urllib.request.urlopen(up_req, context=ctx) as r:
                    self.assertEqual(r.status, 200)

                rep = json.loads(report.read_text())
                self.assertEqual(len(rep["uploads"]), 1)
                self.assertEqual(rep["uploads"][0]["sha256"], hashlib.sha256(payload).hexdigest())
            finally:
                httpd.shutdown()
                httpd.server_close()
                cert_tmp.cleanup()

    def test_airplay_info_pair_setup_and_rtsp(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            report = pathlib.Path(td) / "airplay.json"
            srv, state = mock_airplay.start_server("127.0.0.1", 0, "Mock Apple TV", report)
            t = threading.Thread(target=srv.serve_forever, daemon=True)
            t.start()
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{state.port}/info") as r:
                    plist = plistlib.loads(r.read())
                self.assertEqual(plist["name"], "Mock Apple TV")

                req = urllib.request.Request(
                    f"http://127.0.0.1:{state.port}/pair-setup", data=b"\x06\x01\x01", method="POST"
                )
                with self.assertRaises(urllib.error.HTTPError) as cm:
                    urllib.request.urlopen(req)
                self.assertEqual(cm.exception.code, 403)

                with socket.create_connection(("127.0.0.1", state.port), timeout=3) as s:
                    s.sendall(b"OPTIONS * RTSP/1.0\r\nCSeq: 1\r\n\r\n")
                    data = s.recv(1024)
                self.assertIn(b"RTSP/1.0 200 OK", data)

                rep = json.loads(report.read_text())
                self.assertEqual(rep["pair_setup_attempts"], 1)
                self.assertIn("OPTIONS", rep["rtsp_methods"])
            finally:
                srv.shutdown()
                srv.server_close()

    def test_ipp_get_attributes_and_print_job_pdf(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "jobs"
            report = pathlib.Path(td) / "ipp.json"
            httpd, state = mock_ipp_printer.start_server("127.0.0.1", 0, "Mock AirPrint Laser", out_dir, report)
            t = threading.Thread(target=httpd.serve_forever, daemon=True)
            t.start()
            try:
                # 1. Get-Printer-Attributes
                get_req = (
                    struct.pack(">BBHI", 2, 0, mock_ipp_printer.OP_GET_PRINTER_ATTRIBUTES, 42)
                    + bytes([mock_ipp_printer.TAG_OPERATION_ATTRS])
                    + mock_ipp_printer._enc_attr(mock_ipp_printer.VAL_CHARSET, "attributes-charset", b"utf-8")
                    + bytes([mock_ipp_printer.TAG_END_OF_ATTRS])
                )
                req = urllib.request.Request(
                    f"http://127.0.0.1:{state.port}/ipp/print",
                    data=get_req,
                    headers={"Content-Type": "application/ipp"},
                    method="POST",
                )
                with urllib.request.urlopen(req) as r:
                    resp = r.read()
                self.assertIn(b"Mock AirPrint Laser", resp)

                # 2. Print-Job with sample PDF
                pdf = b"%PDF-1.4\n%Mock IPP Print Job\n%%EOF\n"
                print_req = (
                    struct.pack(">BBHI", 2, 0, mock_ipp_printer.OP_PRINT_JOB, 43)
                    + bytes([mock_ipp_printer.TAG_OPERATION_ATTRS])
                    + mock_ipp_printer._enc_attr(mock_ipp_printer.VAL_CHARSET, "attributes-charset", b"utf-8")
                    + bytes([mock_ipp_printer.TAG_END_OF_ATTRS])
                    + pdf
                )
                req2 = urllib.request.Request(
                    f"http://127.0.0.1:{state.port}/ipp/print",
                    data=print_req,
                    headers={"Content-Type": "application/ipp"},
                    method="POST",
                )
                with urllib.request.urlopen(req2) as r:
                    self.assertEqual(r.status, 200)

                rep = json.loads(report.read_text())
                self.assertEqual(rep["probes"], 1)
                self.assertEqual(len(rep["jobs"]), 1)
                self.assertEqual(rep["jobs"][0]["format"], "application/pdf")
                self.assertEqual(rep["jobs"][0]["sha256"], hashlib.sha256(pdf).hexdigest())
            finally:
                httpd.shutdown()
                httpd.server_close()

    def test_mdns_ptr_and_a_query_response(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            report = pathlib.Path(td) / "mdns.json"
            svcs = mock_mdns_peer.default_services(17000, 16310, 15317)
            resp = mock_mdns_peer.MockMdnsResponder("127.0.0.1", 0, "10.0.2.2", svcs, report)
            t = threading.Thread(target=resp.serve_forever, daemon=True)
            t.start()
            try:
                q = mock_mdns_peer.build_dns_query("_airplay._tcp.local", mock_mdns_peer.QTYPE_PTR, txid=0x1234)
                with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as cli:
                    cli.settimeout(2.0)
                    cli.sendto(q, ("127.0.0.1", resp.port))
                    data, _ = cli.recvfrom(4096)
                txid, flags, _qd, an, _ns, _ar = struct.unpack(">HHHHHH", data[:12])
                self.assertEqual(txid, 0x1234)
                self.assertTrue((flags & 0x8000) != 0)
                self.assertGreaterEqual(an, 4)
                self.assertIn(b"Mock Apple TV", data)
            finally:
                resp.close()


if __name__ == "__main__":
    unittest.main()
