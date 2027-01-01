#!/usr/bin/env python3
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
"""Unit & loopback integration tests for all RenkuOS QEMU E2E host service mocks."""

from __future__ import annotations

import hashlib
import json
import pathlib
import plistlib
import secrets
import socket
import ssl
import struct
import tempfile
import threading
import unittest
import urllib.error
import urllib.request

import mock_airplay
import mock_castv2
import mock_ipp_printer
import mock_localsend
import mock_mdns_peer


def _unverified_ssl_ctx() -> ssl.SSLContext:
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    ctx.check_hostname = False
    ctx.verify_mode = ssl.CERT_NONE
    return ctx


class MockServiceTests(unittest.TestCase):
    def test_localsend_https_pin_decline_upload_and_text(self) -> None:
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

                # 2. Configure PIN -> wrong/missing PIN rejected with 401, right PIN succeeds
                cfg_req = urllib.request.Request(
                    f"{base}/_mock/config",
                    data=json.dumps({"pin": "7373"}).encode("utf-8"),
                    headers={"Content-Type": "application/json"},
                    method="POST",
                )
                with urllib.request.urlopen(cfg_req, context=ctx) as r:
                    self.assertEqual(r.status, 200)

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

                bad_req = urllib.request.Request(
                    f"{base}/api/localsend/v2/prepare-upload?pin=0000",
                    data=prep_body,
                    headers={"Content-Type": "application/json"},
                    method="POST",
                )
                with self.assertRaises(urllib.error.HTTPError) as cm:
                    urllib.request.urlopen(bad_req, context=ctx)
                self.assertEqual(cm.exception.code, 401)

                ok_req = urllib.request.Request(
                    f"{base}/api/localsend/v2/prepare-upload?pin=7373",
                    data=prep_body,
                    headers={"Content-Type": "application/json"},
                    method="POST",
                )
                with urllib.request.urlopen(ok_req, context=ctx) as r:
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

                # 3. Decline mode -> 403
                dec_req = urllib.request.Request(
                    f"{base}/_mock/config",
                    data=json.dumps({"pin": None, "decline": True}).encode("utf-8"),
                    headers={"Content-Type": "application/json"},
                    method="POST",
                )
                with urllib.request.urlopen(dec_req, context=ctx) as r:
                    self.assertEqual(r.status, 200)
                declined = urllib.request.Request(
                    f"{base}/api/localsend/v2/prepare-upload",
                    data=prep_body,
                    headers={"Content-Type": "application/json"},
                    method="POST",
                )
                with self.assertRaises(urllib.error.HTTPError) as cm2:
                    urllib.request.urlopen(declined, context=ctx)
                self.assertEqual(cm2.exception.code, 403)

                rep = json.loads(report.read_text())
                self.assertEqual(len(rep["uploads"]), 1)
                self.assertEqual(rep["uploads"][0]["sha256"], hashlib.sha256(payload).hexdigest())
                self.assertEqual(rep["rejected_pins"], 1)
                self.assertEqual(rep["declined_offers"], 1)
            finally:
                httpd.shutdown()
                httpd.server_close()
                cert_tmp.cleanup()

    def test_airplay_info_srp6a_hap_encrypted_and_wrong_pin(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            report = pathlib.Path(td) / "airplay.json"
            srv, state = mock_airplay.start_server("127.0.0.1", 0, "Mock Apple TV", report, pin="3939")
            t = threading.Thread(target=srv.serve_forever, daemon=True)
            t.start()
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{state.port}/info") as r:
                    plist = plistlib.loads(r.read())
                self.assertEqual(plist["name"], "Mock Apple TV")

                # Full SRP-6a M1 -> M2 -> M3 -> M4 + encrypted OPTIONS *
                with socket.create_connection(("127.0.0.1", state.port), timeout=5) as s:
                    m1 = mock_airplay.tlv8_encode([(0x00, b"\x00"), (0x06, b"\x01"), (0x13, b"\x10\x00\x00\x00")])
                    s.sendall(
                        f"POST /pair-setup RTSP/1.0\r\nCSeq: 1\r\nContent-Length: {len(m1)}\r\n\r\n".encode("ascii") + m1
                    )
                    buf = bytearray()
                    line, _hdrs, m2_body = mock_airplay._read_message(s, buf, None)
                    self.assertIn("200 OK", line)
                    m2 = mock_airplay.tlv8_decode(m2_body)
                    salt = m2[mock_airplay.TLV_SALT]
                    pub_b = m2[mock_airplay.TLV_PUBLIC_KEY]

                    # Client SRP-6a step with matching PIN "3939"
                    n = mock_airplay.SRP_3072_N
                    g = mock_airplay.SRP_3072_G
                    a_priv = int.from_bytes(secrets.token_bytes(32), "big") | 1
                    pub_a_int = pow(g, a_priv, n)
                    pub_a = mock_airplay._int_to_be(pub_a_int)
                    pub_a_pad = mock_airplay._int_to_be(pub_a_int, mock_airplay.SRP_3072_BYTES)
                    b_int = int.from_bytes(pub_b, "big")
                    pub_b_pad = mock_airplay._int_to_be(b_int, mock_airplay.SRP_3072_BYTES)
                    n_pad = mock_airplay._int_to_be(n, mock_airplay.SRP_3072_BYTES)
                    g_pad = mock_airplay._int_to_be(g, mock_airplay.SRP_3072_BYTES)
                    k = int.from_bytes(mock_airplay._sha512(n_pad, g_pad), "big")
                    u = int.from_bytes(mock_airplay._sha512(pub_a_pad, pub_b_pad), "big")
                    x = int.from_bytes(mock_airplay._sha512(salt, mock_airplay._sha512(b"Pair-Setup:3939")), "big")
                    s_int = pow((b_int - k * pow(g, x, n)) % n, a_priv + u * x, n)
                    session_key = mock_airplay._sha512(mock_airplay._int_to_be(s_int))
                    h_ng = bytes(a ^ b for a, b in zip(mock_airplay._sha512(n_pad), mock_airplay._sha512(bytes([g]))))
                    m1_proof = mock_airplay._sha512(
                        h_ng, mock_airplay._sha512(b"Pair-Setup"), salt, pub_a, pub_b, session_key
                    )
                    expected_m2 = mock_airplay._sha512(pub_a, m1_proof, session_key)

                    m3 = mock_airplay.tlv8_encode(
                        [
                            (mock_airplay.TLV_STATE, b"\x03"),
                            (mock_airplay.TLV_PUBLIC_KEY, pub_a),
                            (mock_airplay.TLV_PROOF, m1_proof),
                        ]
                    )
                    s.sendall(
                        f"POST /pair-setup RTSP/1.0\r\nCSeq: 2\r\nContent-Length: {len(m3)}\r\n\r\n".encode("ascii") + m3
                    )
                    line4, _h4, m4_body = mock_airplay._read_message(s, buf, None)
                    self.assertIn("200 OK", line4)
                    m4 = mock_airplay.tlv8_decode(m4_body)
                    self.assertEqual(m4[mock_airplay.TLV_PROOF], expected_m2)

                    # Client-side mirror cipher (Control-Write-Encryption-Key for write, Read for read)
                    cli_write_key = mock_airplay.hkdf_sha512(
                        b"Control-Salt", session_key, b"Control-Write-Encryption-Key", 32
                    )
                    cli_read_key = mock_airplay.hkdf_sha512(
                        b"Control-Salt", session_key, b"Control-Read-Encryption-Key", 32
                    )
                    plain_opt = b"OPTIONS * RTSP/1.0\r\nCSeq: 3\r\n\r\n"
                    aad = struct.pack("<H", len(plain_opt))
                    ct = mock_airplay.aead_chacha20_poly1305_encrypt(cli_write_key, b"\x00" * 12, plain_opt, aad)
                    s.sendall(aad + ct)
                    r_aad = mock_airplay._recv_exact(s, 2)
                    r_len = struct.unpack("<H", r_aad)[0]
                    r_body = mock_airplay._recv_exact(s, r_len + 16)
                    dec = mock_airplay.aead_chacha20_poly1305_decrypt(cli_read_key, b"\x00" * 12, r_body, r_aad)
                    self.assertIn(b"RTSP/1.0 200 OK", dec)

                rep = json.loads(report.read_text())
                self.assertEqual(rep["pair_setup_successes"], 1)
                self.assertEqual(rep["encrypted_requests"], 1)
            finally:
                srv.shutdown()
                srv.server_close()

    def test_airplay_rfc_vectors_and_full_m1_m6_pair_verify_and_backoff(self) -> None:
        # RFC 7748 Section 6.1 X25519 vector
        alice_priv = bytes.fromhex("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a")
        alice_pub = bytes.fromhex("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a")
        bob_priv = bytes.fromhex("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb")
        bob_pub = bytes.fromhex("de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f")
        expected_shared = bytes.fromhex("4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742")
        self.assertEqual(mock_airplay.x25519_public_key(alice_priv), alice_pub)
        self.assertEqual(mock_airplay.x25519_public_key(bob_priv), bob_pub)
        self.assertEqual(mock_airplay.x25519_scalarmult(alice_priv, bob_pub), expected_shared)
        self.assertEqual(mock_airplay.x25519_scalarmult(bob_priv, alice_pub), expected_shared)

        # RFC 8032 Section 7.1 Ed25519 vector 1 (empty message)
        ed_seed = bytes.fromhex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60")
        ed_pub = bytes.fromhex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a")
        ed_sig = bytes.fromhex(
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155"
            "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
        )
        self.assertEqual(mock_airplay.ed25519_public_key(ed_seed), ed_pub)
        self.assertEqual(mock_airplay.ed25519_sign(ed_seed, b""), ed_sig)
        self.assertTrue(mock_airplay.ed25519_verify(ed_pub, b"", ed_sig))
        self.assertFalse(mock_airplay.ed25519_verify(ed_pub, b"x", ed_sig))

        with tempfile.TemporaryDirectory() as td:
            report = pathlib.Path(td) / "airplay_full.json"
            srv, state = mock_airplay.start_server("127.0.0.1", 0, "Mock tvOS 27", report, pin="4242")
            t = threading.Thread(target=srv.serve_forever, daemon=True)
            t.start()
            try:
                # 1. Non-transient Pair-Setup M1-M6 with /pair-pin-start + X-Apple-Client-Name
                client_seed = secrets.token_bytes(32)
                client_ltpk = mock_airplay.ed25519_public_key(client_seed)
                client_id = b"11111111-2222-4333-8444-555555555555"

                with socket.create_connection(("127.0.0.1", state.port), timeout=5) as s:
                    buf = bytearray()
                    s.sendall(
                        b"POST /pair-pin-start HTTP/1.1\r\n"
                        b"User-Agent: AirPlay/320.20\r\n"
                        b"Connection: keep-alive\r\n"
                        b"X-Apple-HKP: 3\r\n"
                        b"X-Apple-Client-Name: RenkuOS\r\n"
                        b"Content-Length: 0\r\n\r\n"
                    )
                    line0, _h0, _b0 = mock_airplay._read_message(s, buf, None)
                    self.assertIn("200 OK", line0)

                    # M1 without TLV_FLAGS (non-transient)
                    m1 = mock_airplay.tlv8_encode([(mock_airplay.TLV_METHOD, b"\x00"), (mock_airplay.TLV_STATE, b"\x01")])
                    s.sendall(
                        f"POST /pair-setup HTTP/1.1\r\nX-Apple-HKP: 3\r\nX-Apple-Client-Name: RenkuOS\r\n"
                        f"Content-Length: {len(m1)}\r\n\r\n".encode("ascii") + m1
                    )
                    line2, _h2, m2_body = mock_airplay._read_message(s, buf, None)
                    self.assertIn("200 OK", line2)
                    m2 = mock_airplay.tlv8_decode(m2_body)
                    salt = m2[mock_airplay.TLV_SALT]
                    pub_b = m2[mock_airplay.TLV_PUBLIC_KEY]

                    n = mock_airplay.SRP_3072_N
                    g = mock_airplay.SRP_3072_G
                    a_priv = int.from_bytes(secrets.token_bytes(32), "big") | 1
                    pub_a_int = pow(g, a_priv, n)
                    pub_a = mock_airplay._int_to_be(pub_a_int)
                    pub_a_pad = mock_airplay._int_to_be(pub_a_int, mock_airplay.SRP_3072_BYTES)
                    b_int = int.from_bytes(pub_b, "big")
                    pub_b_pad = mock_airplay._int_to_be(b_int, mock_airplay.SRP_3072_BYTES)
                    n_pad = mock_airplay._int_to_be(n, mock_airplay.SRP_3072_BYTES)
                    g_pad = mock_airplay._int_to_be(g, mock_airplay.SRP_3072_BYTES)
                    k = int.from_bytes(mock_airplay._sha512(n_pad, g_pad), "big")
                    u = int.from_bytes(mock_airplay._sha512(pub_a_pad, pub_b_pad), "big")
                    x = int.from_bytes(mock_airplay._sha512(salt, mock_airplay._sha512(b"Pair-Setup:4242")), "big")
                    s_int = pow((b_int - k * pow(g, x, n)) % n, a_priv + u * x, n)
                    session_key = mock_airplay._sha512(mock_airplay._int_to_be(s_int))
                    h_ng = bytes(a ^ b for a, b in zip(mock_airplay._sha512(n_pad), mock_airplay._sha512(bytes([g]))))
                    m1_proof = mock_airplay._sha512(
                        h_ng, mock_airplay._sha512(b"Pair-Setup"), salt, pub_a, pub_b, session_key
                    )
                    expected_m2 = mock_airplay._sha512(pub_a, m1_proof, session_key)

                    m3 = mock_airplay.tlv8_encode(
                        [
                            (mock_airplay.TLV_STATE, b"\x03"),
                            (mock_airplay.TLV_PUBLIC_KEY, pub_a),
                            (mock_airplay.TLV_PROOF, m1_proof),
                        ]
                    )
                    s.sendall(
                        f"POST /pair-setup HTTP/1.1\r\nX-Apple-HKP: 3\r\nContent-Length: {len(m3)}\r\n\r\n".encode("ascii") + m3
                    )
                    line4, _h4, m4_body = mock_airplay._read_message(s, buf, None)
                    self.assertIn("200 OK", line4)
                    self.assertEqual(mock_airplay.tlv8_decode(m4_body)[mock_airplay.TLV_PROOF], expected_m2)

                    # M5 in plaintext -> M6 with server Ed25519 identity
                    ios_x = mock_airplay.hkdf_sha512(
                        b"Pair-Setup-Controller-Sign-Salt", session_key, b"Pair-Setup-Controller-Sign-Info", 32
                    )
                    enc_key = mock_airplay.hkdf_sha512(
                        b"Pair-Setup-Encrypt-Salt", session_key, b"Pair-Setup-Encrypt-Info", 32
                    )
                    cli_sig = mock_airplay.ed25519_sign(client_seed, ios_x + client_id + client_ltpk)
                    sub_m5 = mock_airplay.tlv8_encode(
                        [
                            (mock_airplay.TLV_IDENTIFIER, client_id),
                            (mock_airplay.TLV_PUBLIC_KEY, client_ltpk),
                            (mock_airplay.TLV_SIGNATURE, cli_sig),
                        ]
                    )
                    enc_m5 = mock_airplay.aead_chacha20_poly1305_encrypt(enc_key, b"\x00\x00\x00\x00PS-Msg05", sub_m5, b"")
                    m5 = mock_airplay.tlv8_encode(
                        [(mock_airplay.TLV_STATE, b"\x05"), (mock_airplay.TLV_ENCRYPTED_DATA, enc_m5)]
                    )
                    s.sendall(
                        f"POST /pair-setup HTTP/1.1\r\nX-Apple-HKP: 3\r\nContent-Length: {len(m5)}\r\n\r\n".encode("ascii") + m5
                    )
                    line6, _h6, m6_body = mock_airplay._read_message(s, buf, None)
                    self.assertIn("200 OK", line6)
                    m6 = mock_airplay.tlv8_decode(m6_body)
                    plain_m6 = mock_airplay.aead_chacha20_poly1305_decrypt(
                        enc_key, b"\x00\x00\x00\x00PS-Msg06", m6[mock_airplay.TLV_ENCRYPTED_DATA], b""
                    )
                    sub_m6 = mock_airplay.tlv8_decode(plain_m6)
                    atv_id = sub_m6[mock_airplay.TLV_IDENTIFIER]
                    atv_ltpk = sub_m6[mock_airplay.TLV_PUBLIC_KEY]
                    atv_sig = sub_m6[mock_airplay.TLV_SIGNATURE]
                    acc_x = mock_airplay.hkdf_sha512(
                        b"Pair-Setup-Accessory-Sign-Salt", session_key, b"Pair-Setup-Accessory-Sign-Info", 32
                    )
                    self.assertTrue(mock_airplay.ed25519_verify(atv_ltpk, acc_x + atv_id + atv_ltpk, atv_sig))

                # 2. Fresh TCP socket: Pair-Verify M1-M4 -> encrypted OPTIONS *
                with socket.create_connection(("127.0.0.1", state.port), timeout=5) as s2:
                    buf2 = bytearray()
                    c_xpriv = secrets.token_bytes(32)
                    c_xpub = mock_airplay.x25519_public_key(c_xpriv)
                    pv_m1 = mock_airplay.tlv8_encode(
                        [(mock_airplay.TLV_STATE, b"\x01"), (mock_airplay.TLV_PUBLIC_KEY, c_xpub)]
                    )
                    s2.sendall(
                        f"POST /pair-verify HTTP/1.1\r\nX-Apple-HKP: 3\r\nContent-Length: {len(pv_m1)}\r\n\r\n".encode("ascii")
                        + pv_m1
                    )
                    l2, _h2, pv_m2_body = mock_airplay._read_message(s2, buf2, None)
                    self.assertIn("200 OK", l2)
                    pv_m2 = mock_airplay.tlv8_decode(pv_m2_body)
                    s_xpub = pv_m2[mock_airplay.TLV_PUBLIC_KEY]
                    shared = mock_airplay.x25519_scalarmult(c_xpriv, s_xpub)
                    pv_key = mock_airplay.hkdf_sha512(b"Pair-Verify-Encrypt-Salt", shared, b"Pair-Verify-Encrypt-Info", 32)
                    dec_m2 = mock_airplay.aead_chacha20_poly1305_decrypt(
                        pv_key, b"\x00\x00\x00\x00PV-Msg02", pv_m2[mock_airplay.TLV_ENCRYPTED_DATA], b""
                    )
                    sub_pv2 = mock_airplay.tlv8_decode(dec_m2)
                    self.assertEqual(sub_pv2[mock_airplay.TLV_IDENTIFIER], atv_id)
                    self.assertTrue(
                        mock_airplay.ed25519_verify(atv_ltpk, s_xpub + atv_id + c_xpub, sub_pv2[mock_airplay.TLV_SIGNATURE])
                    )

                    pv_sig = mock_airplay.ed25519_sign(client_seed, c_xpub + client_id + s_xpub)
                    sub_pv3 = mock_airplay.tlv8_encode(
                        [(mock_airplay.TLV_IDENTIFIER, client_id), (mock_airplay.TLV_SIGNATURE, pv_sig)]
                    )
                    enc_pv3 = mock_airplay.aead_chacha20_poly1305_encrypt(pv_key, b"\x00\x00\x00\x00PV-Msg03", sub_pv3, b"")
                    pv_m3 = mock_airplay.tlv8_encode(
                        [(mock_airplay.TLV_STATE, b"\x03"), (mock_airplay.TLV_ENCRYPTED_DATA, enc_pv3)]
                    )
                    s2.sendall(
                        f"POST /pair-verify HTTP/1.1\r\nX-Apple-HKP: 3\r\nContent-Length: {len(pv_m3)}\r\n\r\n".encode("ascii")
                        + pv_m3
                    )
                    l4, _h4, pv_m4_body = mock_airplay._read_message(s2, buf2, None)
                    self.assertIn("200 OK", l4)
                    self.assertEqual(mock_airplay.tlv8_decode(pv_m4_body)[mock_airplay.TLV_STATE], b"\x04")

                    # Encrypted OPTIONS * over Pair-Verify keys
                    cli_w = mock_airplay.hkdf_sha512(b"Control-Salt", shared, b"Control-Write-Encryption-Key", 32)
                    cli_r = mock_airplay.hkdf_sha512(b"Control-Salt", shared, b"Control-Read-Encryption-Key", 32)
                    wn = 0
                    rn = 0

                    def send_enc(raw_msg: bytes) -> tuple[str, dict[str, str], bytes]:
                        nonlocal wn, rn
                        enc_out = bytearray()
                        for off in range(0, len(raw_msg), 1024):
                            ch = raw_msg[off : off + 1024]
                            aad = struct.pack("<H", len(ch))
                            nonce = b"\x00\x00\x00\x00" + struct.pack("<Q", wn)
                            wn += 1
                            enc_out.extend(aad + mock_airplay.aead_chacha20_poly1305_encrypt(cli_w, nonce, ch, aad))
                        s2.sendall(enc_out)
                        # Read encrypted response
                        r_buf = bytearray()
                        while b"\r\n\r\n" not in r_buf:
                            r_aad = mock_airplay._recv_exact(s2, 2)
                            r_len = struct.unpack("<H", r_aad)[0]
                            r_body = mock_airplay._recv_exact(s2, r_len + 16)
                            r_nonce = b"\x00\x00\x00\x00" + struct.pack("<Q", rn)
                            rn += 1
                            r_buf.extend(mock_airplay.aead_chacha20_poly1305_decrypt(cli_r, r_nonce, r_body, r_aad))
                        idx = r_buf.index(b"\r\n\r\n")
                        head_lines = bytes(r_buf[:idx]).decode("iso-8859-1").split("\r\n")
                        hdrs: dict[str, str] = {}
                        for hl in head_lines[1:]:
                            if ":" in hl:
                                hk, hv = hl.split(":", 1)
                                hdrs[hk.strip().lower()] = hv.strip()
                        cl = int(hdrs.get("content-length", "0"))
                        del r_buf[: idx + 4]
                        while len(r_buf) < cl:
                            r_aad = mock_airplay._recv_exact(s2, 2)
                            r_len = struct.unpack("<H", r_aad)[0]
                            r_body = mock_airplay._recv_exact(s2, r_len + 16)
                            r_nonce = b"\x00\x00\x00\x00" + struct.pack("<Q", rn)
                            rn += 1
                            r_buf.extend(mock_airplay.aead_chacha20_poly1305_decrypt(cli_r, r_nonce, r_body, r_aad))
                        return head_lines[0], hdrs, bytes(r_buf[:cl])

                    opt_line, _, _ = send_enc(b"OPTIONS * RTSP/1.0\r\nCSeq: 1\r\n\r\n")
                    self.assertIn("200 OK", opt_line)

                    # AirPlay 2 SETUP #1 -> eventPort + encrypted EventChannel -> SETUP #2 (type 130) -> POST /command
                    s1_pl = plistlib.dumps({"sessionUUID": "TEST-SID", "timingProtocol": "NTP"}, fmt=plistlib.FMT_BINARY)
                    s1_line, _, s1_body = send_enc(
                        f"SETUP rtsp://127.0.0.1/1 RTSP/1.0\r\nCSeq: 2\r\nContent-Type: application/x-apple-binary-plist\r\nContent-Length: {len(s1_pl)}\r\n\r\n".encode("ascii")
                        + s1_pl
                    )
                    self.assertIn("200 OK", s1_line)
                    ev_port = plistlib.loads(s1_body)["eventPort"]
                    with socket.create_connection(("127.0.0.1", ev_port), timeout=3) as evs:
                        ev_w = mock_airplay.hkdf_sha512(b"Events-Salt", shared, b"Events-Read-Encryption-Key", 32)
                        ev_r = mock_airplay.hkdf_sha512(b"Events-Salt", shared, b"Events-Write-Encryption-Key", 32)
                        e_aad = mock_airplay._recv_exact(evs, 2)
                        e_len = struct.unpack("<H", e_aad)[0]
                        e_pt = mock_airplay.aead_chacha20_poly1305_decrypt(
                            ev_r, b"\x00" * 12, mock_airplay._recv_exact(evs, e_len + 16), e_aad
                        )
                        self.assertIn(b"POST /command RTSP/1.0", e_pt)
                        ok_ev = b"RTSP/1.0 200 OK\r\nCSeq: 1\r\nContent-Length: 0\r\n\r\n"
                        o_aad = struct.pack("<H", len(ok_ev))
                        evs.sendall(o_aad + mock_airplay.aead_chacha20_poly1305_encrypt(ev_w, b"\x00" * 12, ok_ev, o_aad))

                    s2_pl = plistlib.dumps({"streams": [{"type": 130, "controlType": 1}]}, fmt=plistlib.FMT_BINARY)
                    s2_line, _, s2_body = send_enc(
                        f"SETUP rtsp://127.0.0.1/1 RTSP/1.0\r\nCSeq: 3\r\nContent-Type: application/x-apple-binary-plist\r\nContent-Length: {len(s2_pl)}\r\n\r\n".encode("ascii")
                        + s2_pl
                    )
                    self.assertIn("200 OK", s2_line)
                    self.assertEqual(plistlib.loads(s2_body)["streams"][0]["streamID"], 1)

                    cmd_pl = plistlib.dumps(
                        {
                            "params": {
                                "data": plistlib.dumps(
                                    {
                                        "type": "insertPlayQueueItem",
                                        "item": {
                                            "uuid": "ITEM-1",
                                            "mediaType": "file",
                                            "Content-Location": "http://127.0.0.1:9999/tok/stream.m3u8",
                                        },
                                    },
                                    fmt=plistlib.FMT_BINARY,
                                )
                            }
                        },
                        fmt=plistlib.FMT_BINARY,
                    )
                    cmd_line, _, _ = send_enc(
                        f"POST /command HTTP/1.1\r\nContent-Type: application/x-apple-binary-plist\r\nX-Apple-StreamID: 1\r\nContent-Length: {len(cmd_pl)}\r\n\r\n".encode("ascii")
                        + cmd_pl
                    )
                    self.assertIn("200 OK", cmd_line)

                # 3. Backoff config returns HAP error [03] + retry delay
                cfg_req = urllib.request.Request(
                    f"http://127.0.0.1:{state.port}/_mock/config",
                    data=json.dumps({"backoff_secs": 180}).encode("utf-8"),
                    headers={"Content-Type": "application/json"},
                    method="POST",
                )
                with urllib.request.urlopen(cfg_req) as r:
                    self.assertEqual(r.status, 200)
                with socket.create_connection(("127.0.0.1", state.port), timeout=5) as s3:
                    buf3 = bytearray()
                    m1 = mock_airplay.tlv8_encode([(mock_airplay.TLV_METHOD, b"\x00"), (mock_airplay.TLV_STATE, b"\x01")])
                    s3.sendall(f"POST /pair-setup HTTP/1.1\r\nContent-Length: {len(m1)}\r\n\r\n".encode("ascii") + m1)
                    _l, _h, b_body = mock_airplay._read_message(s3, buf3, None)
                    btlv = mock_airplay.tlv8_decode(b_body)
                    self.assertEqual(btlv[mock_airplay.TLV_ERROR], b"\x03")
                    self.assertEqual(struct.unpack("<H", btlv[mock_airplay.TLV_RETRY_DELAY])[0], 180)

                rep = json.loads(report.read_text())
                self.assertEqual(rep["pair_pin_starts"], 1)
                self.assertIn("RenkuOS", rep["pair_client_names"])
                self.assertEqual(rep["pair_setup_m5_successes"], 1)
                self.assertEqual(rep["pair_verify_successes"], 1)
                self.assertEqual(rep["airplay2_stream_setups"], 1)
                self.assertEqual(rep["event_channel_connections"], 1)
                self.assertIn("insertPlayQueueItem", rep["command_types"])
                self.assertIn("http://127.0.0.1:9999/tok/stream.m3u8", rep["play_urls"])
                self.assertEqual(rep["encrypted_requests"], 4)
            finally:
                srv.shutdown()
                srv.server_close()

    def test_castv2_tls_ping_launch_load_and_stop(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            report = pathlib.Path(td) / "castv2.json"
            cast_srv, rep_srv, state, cert_tmp = mock_castv2.start_server("127.0.0.1", 0, "Mock Chromecast", report)
            t1 = threading.Thread(target=cast_srv.serve_forever, daemon=True)
            t2 = threading.Thread(target=rep_srv.serve_forever, daemon=True)
            t1.start()
            t2.start()
            try:
                ctx = _unverified_ssl_ctx()
                with socket.create_connection(("127.0.0.1", state.port), timeout=5) as raw_sock:
                    with ctx.wrap_socket(raw_sock) as s:
                        s.sendall(mock_castv2.encode_cast_message("sender-0", "receiver-0", mock_castv2.NS_CONNECTION, '{"type":"CONNECT"}'))
                        s.sendall(mock_castv2.encode_cast_message("sender-0", "receiver-0", mock_castv2.NS_HEARTBEAT, '{"type":"PING"}'))
                        hdr = mock_castv2._recv_exact(s, 4)
                        msg = mock_castv2.decode_cast_message(mock_castv2._recv_exact(s, struct.unpack(">I", hdr)[0]))
                        self.assertIn("PONG", msg["payload_utf8"])

                        s.sendall(
                            mock_castv2.encode_cast_message(
                                "sender-0", "receiver-0", mock_castv2.NS_RECEIVER, '{"type":"LAUNCH","requestId":1,"appId":"CC1AD845"}'
                            )
                        )
                        hdr = mock_castv2._recv_exact(s, 4)
                        msg = mock_castv2.decode_cast_message(mock_castv2._recv_exact(s, struct.unpack(">I", hdr)[0]))
                        self.assertIn("mock-cast-transport-1", msg["payload_utf8"])

                        s.sendall(
                            mock_castv2.encode_cast_message(
                                "sender-0",
                                "mock-cast-transport-1",
                                mock_castv2.NS_MEDIA,
                                '{"type":"LOAD","requestId":2,"media":{"contentId":"http://10.0.2.15:8080/x.mjpg","contentType":"multipart/x-mixed-replace"}}',
                            )
                        )
                        hdr = mock_castv2._recv_exact(s, 4)
                        msg = mock_castv2.decode_cast_message(mock_castv2._recv_exact(s, struct.unpack(">I", hdr)[0]))
                        self.assertIn("PLAYING", msg["payload_utf8"])

                with urllib.request.urlopen(f"http://127.0.0.1:{state.report_port}/_mock/report") as r:
                    rep = json.loads(r.read())
                self.assertEqual(rep["pings"], 1)
                self.assertEqual(rep["launches"], ["CC1AD845"])
                self.assertEqual(len(rep["loads"]), 1)
            finally:
                cast_srv.shutdown()
                rep_srv.shutdown()
                cast_srv.server_close()
                rep_srv.server_close()
                cert_tmp.cleanup()

    def test_ipp_print_hold_cancel_and_ipps_cert_rotation(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "jobs"
            report = pathlib.Path(td) / "ipp.json"
            httpd, httpsd, state, cert_tmp = mock_ipp_printer.start_server(
                "127.0.0.1", 0, "Mock AirPrint Laser", out_dir, report, tls_port=0
            )
            t1 = threading.Thread(target=httpd.serve_forever, daemon=True)
            t2 = threading.Thread(target=httpsd.serve_forever, daemon=True)
            t1.start()
            t2.start()
            try:
                # Enable hold_jobs -> Print-Job stays processing -> Cancel-Job cancels it
                cfg_req = urllib.request.Request(
                    f"http://127.0.0.1:{state.port}/_mock/config",
                    data=json.dumps({"hold_jobs": True}).encode("utf-8"),
                    headers={"Content-Type": "application/json"},
                    method="POST",
                )
                with urllib.request.urlopen(cfg_req) as r:
                    self.assertEqual(r.status, 200)

                pdf = b"%PDF-1.4\n%Mock IPP Print Job\n%%EOF\n"
                print_req = (
                    struct.pack(">BBHI", 2, 0, mock_ipp_printer.OP_PRINT_JOB, 43)
                    + bytes([mock_ipp_printer.TAG_OPERATION_ATTRS])
                    + mock_ipp_printer._enc_attr(mock_ipp_printer.VAL_CHARSET, "attributes-charset", b"utf-8")
                    + bytes([mock_ipp_printer.TAG_END_OF_ATTRS])
                    + pdf
                )
                with urllib.request.urlopen(
                    urllib.request.Request(
                        f"http://127.0.0.1:{state.port}/ipp/print",
                        data=print_req,
                        headers={"Content-Type": "application/ipp"},
                        method="POST",
                    )
                ) as r:
                    self.assertEqual(r.status, 200)

                # Verify HTTP/1.1 Transfer-Encoding: chunked Print-Job (used by renku-airprint streaming)
                urf_req = (
                    struct.pack(">BBHI", 2, 0, mock_ipp_printer.OP_PRINT_JOB, 46)
                    + bytes([mock_ipp_printer.TAG_OPERATION_ATTRS])
                    + mock_ipp_printer._enc_attr(mock_ipp_printer.VAL_CHARSET, "attributes-charset", b"utf-8")
                    + bytes([mock_ipp_printer.TAG_END_OF_ATTRS])
                    + b"UNIRAST\x00\x00\x00\x00\x01"
                )
                with socket.create_connection(("127.0.0.1", state.port), timeout=5) as cs:
                    mid = len(urf_req) // 2
                    p1, p2 = urf_req[:mid], urf_req[mid:]
                    req_bytes = (
                        f"POST /ipp/print HTTP/1.1\r\nHost: 127.0.0.1:{state.port}\r\n"
                        f"Content-Type: application/ipp\r\nTransfer-Encoding: chunked\r\n"
                        f"Connection: close\r\n\r\n"
                    ).encode("ascii")
                    req_bytes += f"{len(p1):x}\r\n".encode("ascii") + p1 + b"\r\n"
                    req_bytes += f"{len(p2):x}\r\n".encode("ascii") + p2 + b"\r\n0\r\n\r\n"
                    cs.sendall(req_bytes)
                    resp_bytes = cs.recv(4096)
                    self.assertIn(b"200 OK", resp_bytes)
                self.assertEqual(state.jobs[-1]["format"], "image/urf")

                cancel_req = (
                    struct.pack(">BBHI", 2, 0, mock_ipp_printer.OP_CANCEL_JOB, 44)
                    + bytes([mock_ipp_printer.TAG_OPERATION_ATTRS])
                    + mock_ipp_printer._enc_attr(mock_ipp_printer.VAL_CHARSET, "attributes-charset", b"utf-8")
                    + mock_ipp_printer._enc_attr(mock_ipp_printer.VAL_INTEGER, "job-id", struct.pack(">i", 1))
                    + bytes([mock_ipp_printer.TAG_END_OF_ATTRS])
                )
                with urllib.request.urlopen(
                    urllib.request.Request(
                        f"http://127.0.0.1:{state.port}/ipp/print",
                        data=cancel_req,
                        headers={"Content-Type": "application/ipp"},
                        method="POST",
                    )
                ) as r:
                    self.assertEqual(r.status, 200)

                # Verify IPPS TLS + rotate-cert changes fingerprint
                fp1 = state.tls_fingerprint
                get_req = (
                    struct.pack(">BBHI", 2, 0, mock_ipp_printer.OP_GET_PRINTER_ATTRIBUTES, 45)
                    + bytes([mock_ipp_printer.TAG_OPERATION_ATTRS])
                    + mock_ipp_printer._enc_attr(mock_ipp_printer.VAL_CHARSET, "attributes-charset", b"utf-8")
                    + bytes([mock_ipp_printer.TAG_END_OF_ATTRS])
                )
                with urllib.request.urlopen(
                    urllib.request.Request(
                        f"https://127.0.0.1:{state.tls_port}/ipp/print",
                        data=get_req,
                        headers={"Content-Type": "application/ipp"},
                        method="POST",
                    ),
                    context=_unverified_ssl_ctx(),
                ) as r:
                    self.assertIn(b"ipps://", r.read())

                rot_req = urllib.request.Request(f"http://127.0.0.1:{state.port}/_mock/rotate-cert", data=b"", method="POST")
                with urllib.request.urlopen(rot_req) as r:
                    fp2 = json.loads(r.read())["tls_fingerprint"]
                self.assertNotEqual(fp1, fp2)

                rep = json.loads(report.read_text())
                self.assertEqual(rep["cancellations"], 1)
                self.assertEqual(rep["jobs"][0]["state"], 7)
            finally:
                httpd.shutdown()
                httpsd.shutdown()
                httpd.server_close()
                httpsd.server_close()
                cert_tmp.cleanup()

    def test_mdns_ptr_query_and_goodbye_recording(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            report = pathlib.Path(td) / "mdns.json"
            svcs = mock_mdns_peer.default_services(17000, 16310, 15317, 18009)
            resp = mock_mdns_peer.MockMdnsResponder("127.0.0.1", 0, "10.0.2.2", svcs, report)
            t = threading.Thread(target=resp.serve_forever, daemon=True)
            t.start()
            try:
                q = mock_mdns_peer.build_dns_query("_airplay._tcp.local", mock_mdns_peer.QTYPE_PTR, txid=0x1234)
                with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as cli:
                    cli.settimeout(2.0)
                    cli.sendto(q, ("127.0.0.1", resp.port))
                    data, _ = cli.recvfrom(4096)
                    # Also send a QR=1 TTL=0 goodbye packet and confirm mock records it
                    goodbye = (
                        struct.pack(">HHHHHH", 0, 0x8400, 0, 1, 0, 0)
                        + mock_mdns_peer._rr("_test._tcp.local", mock_mdns_peer.QTYPE_PTR, mock_mdns_peer.encode_dns_name("Demo._test._tcp.local"), ttl=0)
                    )
                    cli.sendto(goodbye, ("127.0.0.1", resp.port))
                    # Wait briefly for UDP goodbye packet to be processed by server thread
                    for _ in range(20):
                        if resp.goodbyes:
                            break
                        threading.Event().wait(0.05)
                txid, flags, _qd, an, _ns, _ar = struct.unpack(">HHHHHH", data[:12])
                self.assertEqual(txid, 0x1234)
                self.assertTrue((flags & 0x8000) != 0)
                self.assertGreaterEqual(an, 4)
                self.assertIn(b"Mock Apple TV", data)
            finally:
                resp.close()
                t.join(timeout=2.0)
            rep = json.loads(report.read_text())
            self.assertEqual(len(rep["goodbyes"]), 1)


if __name__ == "__main__":
    unittest.main()
