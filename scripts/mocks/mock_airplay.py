#!/usr/bin/env python3
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
"""Mock AirPlay 2 / RAOP HTTP+RTSP receiver with real HAP SRP-6a, Ed25519/X25519 & ChaCha20-Poly1305.

Supports:
  - HTTP/RTSP `GET /info` (binary plist with configurable statusFlags and real Ed25519 pk)
  - `POST /pair-pin-start` with `X-Apple-Client-Name` tracking (tvOS 27 requirement)
  - Full RFC 5054 3072-bit SRP-6a (SHA-512) `POST /pair-setup` M1-M4 (transient) and M1-M6 (full)
  - Full X25519 + Ed25519 `POST /pair-verify` M1-M4 against paired client keys
  - HKDF-SHA512 + RFC 8439 ChaCha20-Poly1305 encrypted HAP RTSP/HTTP channel
  - Encrypted/plaintext `OPTIONS *`, `PUT /photo`, `POST /play`, `POST /stop`,
    `ANNOUNCE`, `SETUP`, `RECORD`, `TEARDOWN`
  - `GET /_mock/report` & `POST /_mock/config` (`{"pin": "3939"|"4242", "status_flags": 0x44, "backoff_secs": 0}`)
"""

from __future__ import annotations

import argparse
import hashlib
import hmac
import json
import pathlib
import plistlib
import secrets
import signal
import socket
import socketserver
import struct
import sys
import threading
from typing import Any

# RFC 5054 3072-bit safe prime N
SRP_3072_N = int(
    "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74"
    "020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F1437"
    "4FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7ED"
    "EE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF05"
    "98DA48361C55D39A69163FA8FD24CF5F83655D23DCA3AD961C62F356208552BB"
    "9ED529077096966D670C354E4ABC9804F1746C08CA18217C32905E462E36CE3B"
    "E39E772C180E86039B2783A2EC07A28FB5C55DF06F4C52C9DE2BCBF695581718"
    "3995497CEA956AE515D2261898FA051015728E5A8AAAC42DAD33170D04507A33"
    "A85521ABDF1CBA64ECFB850458DBEF0A8AEA71575D060C7DB3970F85A6E1E4C7"
    "ABF5AE8CDB0933D71E8C94E04A25619DCEE3D2261AD2EE6BF12FFA06D98A0864"
    "D87602733EC86A64521F2B18177B200CBBE117577A615D6C770988C0BAD946E2"
    "08E24FA074E5AB3143DB5BFCE0FD108E4B82D120A93AD2CAFFFFFFFFFFFFFFFF",
    16,
)
SRP_3072_G = 5
SRP_3072_BYTES = 384

TLV_METHOD = 0x00
TLV_IDENTIFIER = 0x01
TLV_SALT = 0x02
TLV_PUBLIC_KEY = 0x03
TLV_PROOF = 0x04
TLV_ENCRYPTED_DATA = 0x05
TLV_STATE = 0x06
TLV_ERROR = 0x07
TLV_RETRY_DELAY = 0x08
TLV_SIGNATURE = 0x0A
TLV_NAME = 0x11
TLV_FLAGS = 0x13

HAP_FLAG_TRANSIENT = 0x10

# --- Pure-stdlib RFC 7748 (X25519) & RFC 8032 (Ed25519) ---

_P25519 = (1 << 255) - 19
_X25519_BASEPOINT = b"\x09" + b"\x00" * 31
_ED_L = (1 << 252) + 27742317777372353535851937790883648493
_ED_D = (-121665 * pow(121666, _P25519 - 2, _P25519)) % _P25519
_ED_I = pow(2, (_P25519 - 1) // 4, _P25519)


def _ed_recover_x(y: int, sign: int) -> int | None:
    if y >= _P25519:
        return None
    u = (y * y - 1) % _P25519
    v = (_ED_D * y * y + 1) % _P25519
    x = (u * pow(v, 3, _P25519) * pow((u * pow(v, 7, _P25519)) % _P25519, (_P25519 - 5) // 8, _P25519)) % _P25519
    vx2 = (v * x * x) % _P25519
    if vx2 == (-u) % _P25519:
        x = (x * _ED_I) % _P25519
    elif vx2 != u:
        return None
    if x == 0 and sign:
        return None
    if (x & 1) != sign:
        x = _P25519 - x
    return x


_ED_BY = (4 * pow(5, _P25519 - 2, _P25519)) % _P25519
_ED_BX = _ed_recover_x(_ED_BY, 0)
assert _ED_BX is not None
_ED_BASE = (_ED_BX, _ED_BY, 1, (_ED_BX * _ED_BY) % _P25519)


def x25519_scalarmult(scalar_bytes: bytes, u_bytes: bytes) -> bytes:
    if len(scalar_bytes) != 32 or len(u_bytes) != 32:
        raise ValueError("X25519 inputs must be 32 bytes")
    k = bytearray(scalar_bytes)
    k[0] &= 248
    k[31] &= 127
    k[31] |= 64
    k_int = int.from_bytes(k, "little")
    u_arr = bytearray(u_bytes)
    u_arr[31] &= 127
    x_1 = int.from_bytes(u_arr, "little") % _P25519
    x_2, z_2 = 1, 0
    x_3, z_3 = x_1, 1
    swap = 0
    for t in range(254, -1, -1):
        k_t = (k_int >> t) & 1
        swap ^= k_t
        if swap:
            x_2, x_3 = x_3, x_2
            z_2, z_3 = z_3, z_2
        swap = k_t
        a = (x_2 + z_2) % _P25519
        aa = (a * a) % _P25519
        b = (x_2 - z_2) % _P25519
        bb = (b * b) % _P25519
        e = (aa - bb) % _P25519
        c = (x_3 + z_3) % _P25519
        d = (x_3 - z_3) % _P25519
        da = (d * a) % _P25519
        cb = (c * b) % _P25519
        x_3 = pow(da + cb, 2, _P25519)
        z_3 = (x_1 * pow(da - cb, 2, _P25519)) % _P25519
        x_2 = (aa * bb) % _P25519
        z_2 = (e * (aa + 121665 * e)) % _P25519
    if swap:
        x_2, x_3 = x_3, x_2
        z_2, z_3 = z_3, z_2
    res = (x_2 * pow(z_2, _P25519 - 2, _P25519)) % _P25519
    return res.to_bytes(32, "little")


def x25519_public_key(priv_bytes: bytes) -> bytes:
    return x25519_scalarmult(priv_bytes, _X25519_BASEPOINT)


def _ed_add(p1: tuple[int, int, int, int], p2: tuple[int, int, int, int]) -> tuple[int, int, int, int]:
    x1, y1, z1, t1 = p1
    x2, y2, z2, t2 = p2
    a = ((y1 - x1) * (y2 - x2)) % _P25519
    b = ((y1 + x1) * (y2 + x2)) % _P25519
    c = (t1 * 2 * _ED_D * t2) % _P25519
    d = (z1 * 2 * z2) % _P25519
    e = (b - a) % _P25519
    f = (d - c) % _P25519
    g = (d + c) % _P25519
    h = (b + a) % _P25519
    return ((e * f) % _P25519, (g * h) % _P25519, (f * g) % _P25519, (e * h) % _P25519)


def _ed_mul(pt: tuple[int, int, int, int], scalar: int) -> tuple[int, int, int, int]:
    acc = (0, 1, 1, 0)
    cur = pt
    s = scalar
    while s > 0:
        if s & 1:
            acc = _ed_add(acc, cur)
        cur = _ed_add(cur, cur)
        s >>= 1
    return acc


def _ed_encode(pt: tuple[int, int, int, int]) -> bytes:
    x, y, z, _t = pt
    inv_z = pow(z, _P25519 - 2, _P25519)
    ax = (x * inv_z) % _P25519
    ay = (y * inv_z) % _P25519
    return (ay | ((ax & 1) << 255)).to_bytes(32, "little")


def _ed_decode(raw: bytes) -> tuple[int, int, int, int] | None:
    if len(raw) != 32:
        return None
    val = int.from_bytes(raw, "little")
    sign = val >> 255
    y = val & ((1 << 255) - 1)
    x = _ed_recover_x(y, sign)
    if x is None:
        return None
    return (x, y, 1, (x * y) % _P25519)


def _ed_clamp_secret(seed: bytes) -> tuple[int, bytes]:
    digest = hashlib.sha512(seed).digest()
    a = bytearray(digest[:32])
    a[0] &= 248
    a[31] &= 127
    a[31] |= 64
    return int.from_bytes(a, "little"), digest[32:]


def ed25519_public_key(seed: bytes) -> bytes:
    s, _ = _ed_clamp_secret(seed)
    return _ed_encode(_ed_mul(_ED_BASE, s))


def ed25519_sign(seed: bytes, msg: bytes) -> bytes:
    s, prefix = _ed_clamp_secret(seed)
    pub = _ed_encode(_ed_mul(_ED_BASE, s))
    r = int.from_bytes(hashlib.sha512(prefix + msg).digest(), "little") % _ED_L
    r_enc = _ed_encode(_ed_mul(_ED_BASE, r))
    k = int.from_bytes(hashlib.sha512(r_enc + pub + msg).digest(), "little") % _ED_L
    sig_s = (r + k * s) % _ED_L
    return r_enc + sig_s.to_bytes(32, "little")


def ed25519_verify(pub_bytes: bytes, msg: bytes, sig: bytes) -> bool:
    if len(pub_bytes) != 32 or len(sig) != 64:
        return False
    pt_a = _ed_decode(pub_bytes)
    pt_r = _ed_decode(sig[:32])
    sig_s = int.from_bytes(sig[32:], "little")
    if pt_a is None or pt_r is None or sig_s >= _ED_L:
        return False
    k = int.from_bytes(hashlib.sha512(sig[:32] + pub_bytes + msg).digest(), "little") % _ED_L
    lhs = _ed_mul(_ED_BASE, sig_s)
    rhs = _ed_add(pt_r, _ed_mul(pt_a, k))
    return (lhs[0] * rhs[2] - rhs[0] * lhs[2]) % _P25519 == 0 and (
        lhs[1] * rhs[2] - rhs[1] * lhs[2]
    ) % _P25519 == 0


def _sha512(*parts: bytes) -> bytes:
    h = hashlib.sha512()
    for p in parts:
        h.update(p)
    return h.digest()


def _int_to_be(n: int, length: int | None = None) -> bytes:
    if length is not None:
        return n.to_bytes(length, "big")
    blen = max(1, (n.bit_length() + 7) // 8)
    return n.to_bytes(blen, "big")


def tlv8_encode(items: list[tuple[int, bytes]]) -> bytes:
    out = bytearray()
    for tag, val in items:
        if not val:
            out.extend((tag, 0))
            continue
        for i in range(0, len(val), 255):
            chunk = val[i : i + 255]
            out.append(tag)
            out.append(len(chunk))
            out.extend(chunk)
    return bytes(out)


def tlv8_decode(data: bytes) -> dict[int, bytes]:
    out: dict[int, bytearray] = {}
    pos = 0
    while pos + 2 <= len(data):
        tag = data[pos]
        ln = data[pos + 1]
        pos += 2
        if pos + ln > len(data):
            break
        out.setdefault(tag, bytearray()).extend(data[pos : pos + ln])
        pos += ln
    return {k: bytes(v) for k, v in out.items()}


def hkdf_sha512(salt: bytes, ikm: bytes, info: bytes, length: int = 32) -> bytes:
    prk = hmac.new(salt, ikm, hashlib.sha512).digest()
    okm = bytearray()
    t = b""
    counter = 1
    while len(okm) < length:
        t = hmac.new(prk, t + info + bytes([counter]), hashlib.sha512).digest()
        okm.extend(t)
        counter += 1
    return bytes(okm[:length])


# --- Pure-stdlib RFC 8439 ChaCha20-Poly1305 ---

def _rotl32(v: int, c: int) -> int:
    return ((v << c) & 0xFFFFFFFF) | (v >> (32 - c))


def _chacha20_block(key: bytes, counter: int, nonce: bytes) -> bytes:
    state = list(struct.unpack("<4I8II3I", b"expand 32-byte k" + key + struct.pack("<I", counter) + nonce))
    w = list(state)

    def qr(a: int, b: int, c: int, d: int) -> None:
        w[a] = (w[a] + w[b]) & 0xFFFFFFFF
        w[d] = _rotl32(w[d] ^ w[a], 16)
        w[c] = (w[c] + w[d]) & 0xFFFFFFFF
        w[b] = _rotl32(w[b] ^ w[c], 12)
        w[a] = (w[a] + w[b]) & 0xFFFFFFFF
        w[d] = _rotl32(w[d] ^ w[a], 8)
        w[c] = (w[c] + w[d]) & 0xFFFFFFFF
        w[b] = _rotl32(w[b] ^ w[c], 7)

    for _ in range(10):
        qr(0, 4, 8, 12)
        qr(1, 5, 9, 13)
        qr(2, 6, 10, 14)
        qr(3, 7, 11, 15)
        qr(0, 5, 10, 15)
        qr(1, 6, 11, 12)
        qr(2, 7, 8, 13)
        qr(3, 4, 9, 14)

    return struct.pack("<16I", *(((w[i] + state[i]) & 0xFFFFFFFF) for i in range(16)))


def _chacha20_xor(key: bytes, counter: int, nonce: bytes, data: bytes) -> bytes:
    out = bytearray(len(data))
    for off in range(0, len(data), 64):
        ks = _chacha20_block(key, counter, nonce)
        counter += 1
        chunk = data[off : off + 64]
        for i, b in enumerate(chunk):
            out[off + i] = b ^ ks[i]
    return bytes(out)


def _poly1305_mac(key: bytes, msg: bytes) -> bytes:
    r = int.from_bytes(key[:16], "little") & 0x0FFFFFFC0FFFFFFC0FFFFFFC0FFFFFFF
    s = int.from_bytes(key[16:32], "little")
    p = (1 << 130) - 5
    acc = 0
    for i in range(0, len(msg), 16):
        block = msg[i : i + 16]
        n = int.from_bytes(block + b"\x01", "little")
        acc = ((acc + n) * r) % p
    return ((acc + s) & ((1 << 128) - 1)).to_bytes(16, "little")


def _pad16(n: int) -> bytes:
    rem = n % 16
    return b"\x00" * ((16 - rem) % 16)


def aead_chacha20_poly1305_encrypt(key: bytes, nonce: bytes, plaintext: bytes, aad: bytes) -> bytes:
    otk = _chacha20_block(key, 0, nonce)[:32]
    ct = _chacha20_xor(key, 1, nonce, plaintext)
    mac_data = aad + _pad16(len(aad)) + ct + _pad16(len(ct)) + struct.pack("<QQ", len(aad), len(ct))
    return ct + _poly1305_mac(otk, mac_data)


def aead_chacha20_poly1305_decrypt(key: bytes, nonce: bytes, ct_and_tag: bytes, aad: bytes) -> bytes:
    if len(ct_and_tag) < 16:
        raise ValueError("truncated AEAD ciphertext")
    ct, tag = ct_and_tag[:-16], ct_and_tag[-16:]
    otk = _chacha20_block(key, 0, nonce)[:32]
    mac_data = aad + _pad16(len(aad)) + ct + _pad16(len(ct)) + struct.pack("<QQ", len(aad), len(ct))
    expected = _poly1305_mac(otk, mac_data)
    if not hmac.compare_digest(expected, tag):
        raise ValueError("Poly1305 tag mismatch")
    return _chacha20_xor(key, 1, nonce, ct)


class HapServerCipher:
    """Server-side HAP Control-Channel ChaCha20-Poly1305 cipher (swapped keys)."""

    def __init__(
        self,
        session_key: bytes,
        salt: bytes = b"Control-Salt",
        write_info: bytes = b"Control-Read-Encryption-Key",
        read_info: bytes = b"Control-Write-Encryption-Key",
    ):
        self.write_key = hkdf_sha512(salt, session_key, write_info, 32)
        self.read_key = hkdf_sha512(salt, session_key, read_info, 32)
        self.write_nonce = 0
        self.read_nonce = 0

    def encrypt_blocks(self, plaintext: bytes) -> bytes:
        out = bytearray()
        for off in range(0, len(plaintext), 1024):
            chunk = plaintext[off : off + 1024]
            aad = struct.pack("<H", len(chunk))
            nonce = b"\x00\x00\x00\x00" + struct.pack("<Q", self.write_nonce)
            self.write_nonce += 1
            out.extend(aad)
            out.extend(aead_chacha20_poly1305_encrypt(self.write_key, nonce, chunk, aad))
        return bytes(out)

    def decrypt_block(self, conn: socket.socket) -> bytes | None:
        aad = _recv_exact(conn, 2)
        if aad is None:
            return None
        blen = struct.unpack("<H", aad)[0]
        body = _recv_exact(conn, blen + 16)
        if body is None:
            return None
        nonce = b"\x00\x00\x00\x00" + struct.pack("<Q", self.read_nonce)
        self.read_nonce += 1
        return aead_chacha20_poly1305_decrypt(self.read_key, nonce, body, aad)


class SrpServerSession:
    def __init__(self, username: str, password: str):
        self.username = username
        self.salt = secrets.token_bytes(16)
        self.b_priv = int.from_bytes(secrets.token_bytes(32), "big") | 1
        inner = _sha512(f"{username}:{password}".encode("utf-8"))
        x = int.from_bytes(_sha512(self.salt, inner), "big")
        self.v = pow(SRP_3072_G, x, SRP_3072_N)
        n_bytes = _int_to_be(SRP_3072_N, SRP_3072_BYTES)
        g_padded = _int_to_be(SRP_3072_G, SRP_3072_BYTES)
        k = int.from_bytes(_sha512(n_bytes, g_padded), "big")
        pub_b_int = (k * self.v + pow(SRP_3072_G, self.b_priv, SRP_3072_N)) % SRP_3072_N
        self.pub_b = _int_to_be(pub_b_int)
        self.pub_b_padded = _int_to_be(pub_b_int, SRP_3072_BYTES)

    def verify_client(self, client_a: bytes, client_m1: bytes) -> tuple[bytes, bytes] | None:
        if not client_a or len(client_a) > SRP_3072_BYTES or len(client_m1) != 64:
            return None
        a_int = int.from_bytes(client_a, "big")
        if a_int <= 0 or a_int >= SRP_3072_N:
            return None
        a_padded = _int_to_be(a_int, SRP_3072_BYTES)
        a_trim = _int_to_be(a_int)
        u = int.from_bytes(_sha512(a_padded, self.pub_b_padded), "big")
        if u == 0:
            return None
        s_int = pow((a_int * pow(self.v, u, SRP_3072_N)) % SRP_3072_N, self.b_priv, SRP_3072_N)
        if s_int == 0:
            return None
        session_key = _sha512(_int_to_be(s_int))
        n_bytes = _int_to_be(SRP_3072_N, SRP_3072_BYTES)
        h_n = _sha512(n_bytes)
        h_g = _sha512(bytes([SRP_3072_G]))
        h_ng = bytes(a ^ b for a, b in zip(h_n, h_g))
        h_user = _sha512(self.username.encode("utf-8"))
        expected_m1 = _sha512(h_ng, h_user, self.salt, a_trim, self.pub_b, session_key)
        if not hmac.compare_digest(expected_m1, client_m1):
            return None
        server_m2 = _sha512(a_trim, client_m1, session_key)
        return server_m2, session_key


class MockAirPlayState:
    def __init__(self, name: str, port: int, require_pin: str = "3939"):
        self.lock = threading.Lock()
        self.name = name
        self.port = port
        self.device_id = "AA:BB:CC:DD:EE:01"
        self.ed25519_seed = secrets.token_bytes(32)
        self.ed25519_pub = ed25519_public_key(self.ed25519_seed)
        self.paired_clients: dict[bytes, bytes] = {}
        self.require_pin = require_pin
        self.status_flags = 0x44
        self.backoff_secs = 0
        self.photo_not_implemented = False
        self.requests: list[dict[str, Any]] = []
        self.pair_pin_starts: int = 0
        self.pair_client_names: list[str] = []
        self.pair_setup_attempts: int = 0
        self.pair_setup_successes: int = 0
        self.pair_setup_m5_successes: int = 0
        self.pair_setup_failures: int = 0
        self.pair_verify_successes: int = 0
        self.pair_verify_failures: int = 0
        self.airplay2_stream_setups: int = 0
        self.event_channel_connections: int = 0
        self.command_types: list[str] = []
        self.play_urls: list[str] = []
        self.encrypted_requests: int = 0
        self.photos_received: int = 0
        self.play_requests: int = 0
        self.stop_requests: int = 0
        self.rtsp_methods: list[str] = []

    def info_plist(self) -> bytes:
        with self.lock:
            flags = self.status_flags
        return plistlib.dumps(
            {
                "deviceid": self.device_id,
                "features": 0x5A7FFFF7,
                "model": "AppleTV5,3",
                "name": self.name,
                "pi": "11111111-2222-3333-4444-555555555555",
                "pk": self.ed25519_pub,
                "srcvers": "366.0",
                "statusFlags": flags,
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
                "status_flags": self.status_flags,
                "backoff_secs": self.backoff_secs,
                "pair_pin_starts": self.pair_pin_starts,
                "pair_client_names": list(self.pair_client_names),
                "pair_setup_attempts": self.pair_setup_attempts,
                "pair_setup_successes": self.pair_setup_successes,
                "pair_setup_m5_successes": self.pair_setup_m5_successes,
                "pair_setup_failures": self.pair_setup_failures,
                "pair_verify_successes": self.pair_verify_successes,
                "pair_verify_failures": self.pair_verify_failures,
                "paired_client_count": len(self.paired_clients),
                "photo_not_implemented": self.photo_not_implemented,
                "airplay2_stream_setups": self.airplay2_stream_setups,
                "event_channel_connections": self.event_channel_connections,
                "command_types": list(self.command_types),
                "play_urls": list(self.play_urls),
                "encrypted_requests": self.encrypted_requests,
                "photos_received": self.photos_received,
                "play_requests": self.play_requests,
                "stop_requests": self.stop_requests,
                "rtsp_methods": list(self.rtsp_methods),
                "requests": list(self.requests),
            }

    def write_report(self, path: pathlib.Path | None) -> None:
        if path is None:
            return
        path.parent.mkdir(parents=True, exist_ok=True)
        payload = json.dumps(self.snapshot(), indent=2)
        tmp = path.with_name(f".{path.name}.{threading.get_ident()}.tmp")
        tmp.write_text(payload, encoding="utf-8")
        tmp.replace(path)


def _recv_exact(conn: socket.socket, n: int) -> bytes | None:
    buf = bytearray()
    while len(buf) < n:
        chunk = conn.recv(n - len(buf))
        if not chunk:
            return None
        buf.extend(chunk)
    return bytes(buf)


def _read_message(
    conn: socket.socket, buf: bytearray, cipher: HapServerCipher | None
) -> tuple[str, dict[str, str], bytes] | None:
    def fill() -> bool:
        if cipher is not None:
            pt = cipher.decrypt_block(conn)
            if pt is None:
                return False
            buf.extend(pt)
            return True
        chunk = conn.recv(4096)
        if not chunk:
            return False
        buf.extend(chunk)
        return True

    while b"\r\n\r\n" not in buf:
        if not fill():
            return None
        if len(buf) > 128 * 1024:
            return None
    idx = buf.index(b"\r\n\r\n")
    head = bytes(buf[:idx])
    del buf[: idx + 4]
    lines = head.decode("iso-8859-1", errors="replace").split("\r\n")
    request_line = lines[0]
    headers: dict[str, str] = {}
    for line in lines[1:]:
        if ":" in line:
            k, v = line.split(":", 1)
            headers[k.strip().lower()] = v.strip()
    cl = int(headers.get("content-length", "0"))
    while len(buf) < cl:
        if not fill():
            break
    body = bytes(buf[:cl])
    del buf[:cl]
    return request_line, headers, body


def make_handler(state: MockAirPlayState, report_path: pathlib.Path | None):
    class Handler(socketserver.BaseRequestHandler):
        def handle(self) -> None:
            self.request.settimeout(10.0)
            buf = bytearray()
            cipher: HapServerCipher | None = None
            shared_secret: bytes | None = None
            event_listener: socket.socket | None = None
            srp_session: SrpServerSession | None = None
            srp_transient: bool = True
            pending_m5_key: bytes | None = None
            pv_state: tuple[bytes, bytes, bytes, bytes] | None = None

            def send_raw(data: bytes) -> None:
                if cipher is not None:
                    self.request.sendall(cipher.encrypt_blocks(data))
                else:
                    self.request.sendall(data)

            while True:
                try:
                    msg = _read_message(self.request, buf, cipher)
                except (socket.timeout, OSError, ValueError):
                    break
                if msg is None:
                    break
                req_line, headers, body = msg
                parts = req_line.split()
                if len(parts) < 3:
                    break
                method, path, proto = parts[0], parts[1], parts[2]
                cseq = headers.get("cseq", "1")
                is_rtsp = proto.startswith("RTSP/")
                proto_out = "RTSP/1.0" if is_rtsp else "HTTP/1.1"
                cseq_hdr = f"CSeq: {cseq}\r\n" if is_rtsp else ""

                with state.lock:
                    state.requests.append(
                        {"method": method, "path": path, "proto": proto, "body_len": len(body), "encrypted": cipher is not None}
                    )
                    if cipher is not None:
                        state.encrypted_requests += 1
                    if is_rtsp:
                        state.rtsp_methods.append(method)

                if method == "GET" and path == "/_mock/report":
                    payload = json.dumps(state.snapshot()).encode("utf-8")
                    send_raw(
                        f"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n"
                        f"Content-Length: {len(payload)}\r\nConnection: close\r\n\r\n".encode("ascii") + payload
                    )
                    break

                if method == "POST" and path == "/_mock/config":
                    try:
                        cfg = json.loads(body.decode("utf-8")) if body else {}
                    except Exception:
                        cfg = {}
                    with state.lock:
                        if "pin" in cfg:
                            state.require_pin = str(cfg["pin"]) if cfg["pin"] else "3939"
                        if "status_flags" in cfg:
                            state.status_flags = int(cfg["status_flags"])
                        if "backoff_secs" in cfg:
                            state.backoff_secs = max(0, int(cfg["backoff_secs"]))
                        if "photo_not_implemented" in cfg:
                            state.photo_not_implemented = bool(cfg["photo_not_implemented"])
                        if cfg.get("clear_pairings"):
                            state.paired_clients.clear()
                    state.write_report(report_path)
                    payload = json.dumps(
                        {
                            "ok": True,
                            "pin": state.require_pin,
                            "status_flags": state.status_flags,
                            "backoff_secs": state.backoff_secs,
                            "photo_not_implemented": state.photo_not_implemented,
                        }
                    ).encode("utf-8")
                    send_raw(
                        f"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n"
                        f"Content-Length: {len(payload)}\r\nConnection: close\r\n\r\n".encode("ascii") + payload
                    )
                    break

                if method == "GET" and path == "/info":
                    payload = state.info_plist()
                    send_raw(
                        f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Type: application/x-apple-binary-plist\r\n"
                        f"Content-Length: {len(payload)}\r\n\r\n".encode("ascii") + payload
                    )
                    state.write_report(report_path)
                    continue

                if method == "POST" and path == "/pair-pin-start":
                    client_name = headers.get("x-apple-client-name", "").strip()
                    with state.lock:
                        state.pair_pin_starts += 1
                        if client_name:
                            state.pair_client_names.append(client_name)
                    state.write_report(report_path)
                    send_raw(f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Length: 0\r\n\r\n".encode("ascii"))
                    continue

                if method == "POST" and path == "/pair-setup":
                    tlv = tlv8_decode(body)
                    st_bytes = tlv.get(TLV_STATE, b"")
                    step = st_bytes[0] if len(st_bytes) == 1 else 0
                    client_name = headers.get("x-apple-client-name", "").strip()
                    with state.lock:
                        pin = state.require_pin
                        backoff_secs = state.backoff_secs
                        state.pair_setup_attempts += 1
                        if step == 1 and client_name:
                            state.pair_client_names.append(client_name)

                    if step == 1:
                        if backoff_secs > 0:
                            err_tlv = tlv8_encode(
                                [
                                    (TLV_STATE, b"\x02"),
                                    (TLV_ERROR, b"\x03"),
                                    (TLV_RETRY_DELAY, struct.pack("<H", min(backoff_secs, 65535))),
                                ]
                            )
                            state.write_report(report_path)
                            send_raw(
                                f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Type: application/octet-stream\r\n"
                                f"Content-Length: {len(err_tlv)}\r\n\r\n".encode("ascii") + err_tlv
                            )
                            continue
                        flags = int.from_bytes(tlv.get(TLV_FLAGS, b""), "little")
                        srp_transient = bool(flags & HAP_FLAG_TRANSIENT)
                        pending_m5_key = None
                        srp_session = SrpServerSession("Pair-Setup", pin)
                        m2 = tlv8_encode(
                            [
                                (TLV_STATE, b"\x02"),
                                (TLV_SALT, srp_session.salt),
                                (TLV_PUBLIC_KEY, srp_session.pub_b),
                            ]
                        )
                        state.write_report(report_path)
                        send_raw(
                            f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Type: application/octet-stream\r\n"
                            f"Content-Length: {len(m2)}\r\n\r\n".encode("ascii") + m2
                        )
                        continue

                    if step == 3 and srp_session is not None:
                        verified = srp_session.verify_client(tlv.get(TLV_PUBLIC_KEY, b""), tlv.get(TLV_PROOF, b""))
                        srp_session = None
                        if verified is None:
                            with state.lock:
                                state.pair_setup_failures += 1
                            state.write_report(report_path)
                            err_tlv = tlv8_encode([(TLV_STATE, b"\x04"), (TLV_ERROR, b"\x02")])
                            send_raw(
                                f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Type: application/octet-stream\r\n"
                                f"Content-Length: {len(err_tlv)}\r\n\r\n".encode("ascii") + err_tlv
                            )
                            continue
                        server_m2, session_key = verified
                        m4 = tlv8_encode([(TLV_STATE, b"\x04"), (TLV_PROOF, server_m2)])
                        if srp_transient:
                            with state.lock:
                                state.pair_setup_successes += 1
                            state.write_report(report_path)
                            # Send M4 in plaintext, then upgrade this TCP connection to encrypted HAP!
                            send_raw(
                                f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Type: application/octet-stream\r\n"
                                f"Content-Length: {len(m4)}\r\n\r\n".encode("ascii") + m4
                            )
                            cipher = HapServerCipher(session_key)
                        else:
                            # Non-transient interactive PIN Pair-Setup: keep plaintext for M5->M6!
                            pending_m5_key = session_key
                            state.write_report(report_path)
                            send_raw(
                                f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Type: application/octet-stream\r\n"
                                f"Content-Length: {len(m4)}\r\n\r\n".encode("ascii") + m4
                            )
                        continue

                    if step == 5 and pending_m5_key is not None:
                        sess_key = pending_m5_key
                        pending_m5_key = None
                        enc_m5 = tlv.get(TLV_ENCRYPTED_DATA, b"")
                        enc_key = hkdf_sha512(b"Pair-Setup-Encrypt-Salt", sess_key, b"Pair-Setup-Encrypt-Info", 32)
                        ok_m5 = False
                        try:
                            plain_m5 = aead_chacha20_poly1305_decrypt(enc_key, b"\x00\x00\x00\x00PS-Msg05", enc_m5, b"")
                            sub_m5 = tlv8_decode(plain_m5)
                            client_id = sub_m5.get(TLV_IDENTIFIER, b"")
                            client_ltpk = sub_m5.get(TLV_PUBLIC_KEY, b"")
                            client_sig = sub_m5.get(TLV_SIGNATURE, b"")
                            ios_x = hkdf_sha512(
                                b"Pair-Setup-Controller-Sign-Salt",
                                sess_key,
                                b"Pair-Setup-Controller-Sign-Info",
                                32,
                            )
                            if client_id and ed25519_verify(client_ltpk, ios_x + client_id + client_ltpk, client_sig):
                                ok_m5 = True
                        except ValueError:
                            ok_m5 = False

                        if not ok_m5:
                            with state.lock:
                                state.pair_setup_failures += 1
                            state.write_report(report_path)
                            err_tlv = tlv8_encode([(TLV_STATE, b"\x06"), (TLV_ERROR, b"\x02")])
                            send_raw(
                                f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Type: application/octet-stream\r\n"
                                f"Content-Length: {len(err_tlv)}\r\n\r\n".encode("ascii") + err_tlv
                            )
                            continue

                        acc_x = hkdf_sha512(
                            b"Pair-Setup-Accessory-Sign-Salt",
                            sess_key,
                            b"Pair-Setup-Accessory-Sign-Info",
                            32,
                        )
                        atv_id = state.device_id.encode("ascii")
                        atv_sig = ed25519_sign(state.ed25519_seed, acc_x + atv_id + state.ed25519_pub)
                        sub_m6 = tlv8_encode(
                            [
                                (TLV_IDENTIFIER, atv_id),
                                (TLV_PUBLIC_KEY, state.ed25519_pub),
                                (TLV_SIGNATURE, atv_sig),
                            ]
                        )
                        enc_m6 = aead_chacha20_poly1305_encrypt(enc_key, b"\x00\x00\x00\x00PS-Msg06", sub_m6, b"")
                        m6 = tlv8_encode([(TLV_STATE, b"\x06"), (TLV_ENCRYPTED_DATA, enc_m6)])
                        with state.lock:
                            state.paired_clients[client_id] = client_ltpk
                            state.pair_setup_successes += 1
                            state.pair_setup_m5_successes += 1
                        state.write_report(report_path)
                        send_raw(
                            f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Type: application/octet-stream\r\n"
                            f"Content-Length: {len(m6)}\r\n\r\n".encode("ascii") + m6
                        )
                        continue

                    with state.lock:
                        state.pair_setup_failures += 1
                    state.write_report(report_path)
                    err_tlv = tlv8_encode([(TLV_STATE, b"\x02"), (TLV_ERROR, b"\x02")])
                    status_str = "200 OK" if is_rtsp else "403 Forbidden"
                    send_raw(
                        f"{proto_out} {status_str}\r\n{cseq_hdr}Content-Type: application/octet-stream\r\n"
                        f"Content-Length: {len(err_tlv)}\r\n\r\n".encode("ascii") + err_tlv
                    )
                    continue

                if method == "POST" and path == "/pair-verify":
                    tlv = tlv8_decode(body)
                    st_bytes = tlv.get(TLV_STATE, b"")
                    step = st_bytes[0] if len(st_bytes) == 1 else 0

                    if step == 1:
                        client_pub = tlv.get(TLV_PUBLIC_KEY, b"")
                        if len(client_pub) != 32 or client_pub == b"\x00" * 32:
                            with state.lock:
                                state.pair_verify_failures += 1
                            err_tlv = tlv8_encode([(TLV_STATE, b"\x02"), (TLV_ERROR, b"\x02")])
                            send_raw(
                                f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Type: application/octet-stream\r\n"
                                f"Content-Length: {len(err_tlv)}\r\n\r\n".encode("ascii") + err_tlv
                            )
                            continue
                        s_priv = secrets.token_bytes(32)
                        s_pub = x25519_public_key(s_priv)
                        shared = x25519_scalarmult(s_priv, client_pub)
                        if shared == b"\x00" * 32:
                            with state.lock:
                                state.pair_verify_failures += 1
                            err_tlv = tlv8_encode([(TLV_STATE, b"\x02"), (TLV_ERROR, b"\x02")])
                            send_raw(
                                f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Type: application/octet-stream\r\n"
                                f"Content-Length: {len(err_tlv)}\r\n\r\n".encode("ascii") + err_tlv
                            )
                            continue
                        pv_key = hkdf_sha512(b"Pair-Verify-Encrypt-Salt", shared, b"Pair-Verify-Encrypt-Info", 32)
                        atv_id = state.device_id.encode("ascii")
                        atv_sig = ed25519_sign(state.ed25519_seed, s_pub + atv_id + client_pub)
                        sub_m2 = tlv8_encode([(TLV_IDENTIFIER, atv_id), (TLV_SIGNATURE, atv_sig)])
                        enc_m2 = aead_chacha20_poly1305_encrypt(pv_key, b"\x00\x00\x00\x00PV-Msg02", sub_m2, b"")
                        pv_state = (shared, pv_key, s_pub, client_pub)
                        m2 = tlv8_encode(
                            [
                                (TLV_STATE, b"\x02"),
                                (TLV_PUBLIC_KEY, s_pub),
                                (TLV_ENCRYPTED_DATA, enc_m2),
                            ]
                        )
                        state.write_report(report_path)
                        send_raw(
                            f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Type: application/octet-stream\r\n"
                            f"Content-Length: {len(m2)}\r\n\r\n".encode("ascii") + m2
                        )
                        continue

                    if step == 3 and pv_state is not None:
                        shared, pv_key, s_pub, client_pub = pv_state
                        pv_state = None
                        enc_m3 = tlv.get(TLV_ENCRYPTED_DATA, b"")
                        ok_pv = False
                        try:
                            plain_m3 = aead_chacha20_poly1305_decrypt(pv_key, b"\x00\x00\x00\x00PV-Msg03", enc_m3, b"")
                            sub_m3 = tlv8_decode(plain_m3)
                            client_id = sub_m3.get(TLV_IDENTIFIER, b"")
                            client_sig = sub_m3.get(TLV_SIGNATURE, b"")
                            with state.lock:
                                client_ltpk = state.paired_clients.get(client_id)
                            if client_ltpk is not None and ed25519_verify(
                                client_ltpk, client_pub + client_id + s_pub, client_sig
                            ):
                                ok_pv = True
                        except ValueError:
                            ok_pv = False

                        if not ok_pv:
                            with state.lock:
                                state.pair_verify_failures += 1
                            state.write_report(report_path)
                            err_tlv = tlv8_encode([(TLV_STATE, b"\x04"), (TLV_ERROR, b"\x02")])
                            send_raw(
                                f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Type: application/octet-stream\r\n"
                                f"Content-Length: {len(err_tlv)}\r\n\r\n".encode("ascii") + err_tlv
                            )
                            continue

                        with state.lock:
                            state.pair_verify_successes += 1
                        state.write_report(report_path)
                        m4 = tlv8_encode([(TLV_STATE, b"\x04")])
                        send_raw(
                            f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Type: application/octet-stream\r\n"
                            f"Content-Length: {len(m4)}\r\n\r\n".encode("ascii") + m4
                        )
                        shared_secret = shared
                        cipher = HapServerCipher(shared)
                        continue

                    with state.lock:
                        state.pair_verify_failures += 1
                    state.write_report(report_path)
                    err_tlv = tlv8_encode([(TLV_STATE, b"\x04"), (TLV_ERROR, b"\x02")])
                    send_raw(
                        f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Type: application/octet-stream\r\n"
                        f"Content-Length: {len(err_tlv)}\r\n\r\n".encode("ascii") + err_tlv
                    )
                    continue

                if method == "SETUP":
                    parsed_setup: dict[str, Any] = {}
                    if body:
                        try:
                            parsed_setup = plistlib.loads(body)
                        except Exception:
                            parsed_setup = {}
                    if isinstance(parsed_setup.get("streams"), list):
                        streams = parsed_setup["streams"]
                        has_130 = any(isinstance(s, dict) and s.get("type") == 130 for s in streams)
                        if has_130:
                            with state.lock:
                                state.airplay2_stream_setups += 1
                            resp_pl = plistlib.dumps(
                                {"streams": [{"type": 130, "streamID": 1}]},
                                fmt=plistlib.FMT_BINARY,
                            )
                            state.write_report(report_path)
                            send_raw(
                                f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Type: application/x-apple-binary-plist\r\n"
                                f"Content-Length: {len(resp_pl)}\r\n\r\n".encode("ascii") + resp_pl
                            )
                            continue
                    # Base AirPlay 2 session SETUP: open ephemeral eventPort listener
                    if event_listener is not None:
                        try:
                            event_listener.close()
                        except OSError:
                            pass
                    ev_srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
                    ev_srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                    ev_srv.bind((self.server.server_address[0], 0))
                    ev_srv.listen(1)
                    ev_port = ev_srv.getsockname()[1]
                    event_listener = ev_srv
                    ev_secret = shared_secret

                    def _accept_event_channel(lsock: socket.socket, sec: bytes | None) -> None:
                        try:
                            lsock.settimeout(5.0)
                            conn, _ = lsock.accept()
                            with state.lock:
                                state.event_channel_connections += 1
                            state.write_report(report_path)
                            conn.settimeout(5.0)
                            if sec is not None:
                                ev_cipher = HapServerCipher(
                                    sec,
                                    salt=b"Events-Salt",
                                    write_info=b"Events-Write-Encryption-Key",
                                    read_info=b"Events-Read-Encryption-Key",
                                )
                                ev_pl = plistlib.dumps(
                                    {
                                        "params": {
                                            "data": plistlib.dumps(
                                                {"type": "playbackState", "name": "playing"},
                                                fmt=plistlib.FMT_BINARY,
                                            )
                                        }
                                    },
                                    fmt=plistlib.FMT_BINARY,
                                )
                                ev_req = (
                                    f"POST /command RTSP/1.0\r\nCSeq: 1\r\n"
                                    f"Content-Type: application/x-apple-binary-plist\r\n"
                                    f"Content-Length: {len(ev_pl)}\r\n\r\n".encode("ascii")
                                    + ev_pl
                                )
                                conn.sendall(ev_cipher.encrypt_blocks(ev_req))
                                _read_message(conn, bytearray(), ev_cipher)
                            conn.close()
                        except Exception:
                            pass
                        finally:
                            try:
                                lsock.close()
                            except OSError:
                                pass

                    threading.Thread(target=_accept_event_channel, args=(ev_srv, ev_secret), daemon=True).start()
                    resp_pl = plistlib.dumps({"skipRecord": True, "eventPort": ev_port}, fmt=plistlib.FMT_BINARY)
                    state.write_report(report_path)
                    send_raw(
                        f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Type: application/x-apple-binary-plist\r\n"
                        f"Content-Length: {len(resp_pl)}\r\n\r\n".encode("ascii") + resp_pl
                    )
                    continue

                if method == "POST" and path == "/command":
                    try:
                        outer = plistlib.loads(body) if body else {}
                        inner_raw = outer.get("params", {}).get("data", b"")
                        cmd = plistlib.loads(inner_raw) if isinstance(inner_raw, bytes) and inner_raw else {}
                    except Exception:
                        cmd = {}
                    cmd_type = str(cmd.get("type", ""))
                    with state.lock:
                        if cmd_type:
                            state.command_types.append(cmd_type)
                        if cmd_type == "insertPlayQueueItem":
                            state.play_requests += 1
                            loc = cmd.get("item", {}).get("Content-Location")
                            if isinstance(loc, str):
                                state.play_urls.append(loc)
                        elif cmd_type == "removePlayQueueItem":
                            state.stop_requests += 1
                    state.write_report(report_path)
                    send_raw(f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Length: 0\r\n\r\n".encode("ascii"))
                    continue

                if method == "PUT" and path == "/photo":
                    with state.lock:
                        reject_photo = state.photo_not_implemented
                        if not reject_photo:
                            state.photos_received += 1
                    state.write_report(report_path)
                    if reject_photo:
                        send_raw(
                            f"{proto_out} 501 Not Implemented\r\n{cseq_hdr}Content-Length: 0\r\n\r\n".encode("ascii")
                        )
                    else:
                        send_raw(f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Length: 0\r\n\r\n".encode("ascii"))
                    continue

                if method == "POST" and path == "/play":
                    with state.lock:
                        state.play_requests += 1
                    state.write_report(report_path)
                    send_raw(f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Length: 0\r\n\r\n".encode("ascii"))
                    continue

                if method == "POST" and path == "/stop":
                    with state.lock:
                        state.stop_requests += 1
                    state.write_report(report_path)
                    send_raw(f"{proto_out} 200 OK\r\n{cseq_hdr}Content-Length: 0\r\n\r\n".encode("ascii"))
                    continue

                extra = (
                    "Public: ANNOUNCE, SETUP, RECORD, PAUSE, FLUSH, TEARDOWN, OPTIONS, GET_PARAMETER, SET_PARAMETER\r\n"
                    if is_rtsp
                    else ""
                )
                state.write_report(report_path)
                send_raw(f"{proto_out} 200 OK\r\n{cseq_hdr}{extra}Content-Length: 0\r\n\r\n".encode("ascii"))
                if method == "TEARDOWN":
                    break

    return Handler


class ReusableThreadingTCPServer(socketserver.ThreadingTCPServer):
    allow_reuse_address = True


def start_server(
    bind: str, port: int, name: str, report_path: pathlib.Path | None, pin: str = "3939"
) -> tuple[ReusableThreadingTCPServer, MockAirPlayState]:
    srv = ReusableThreadingTCPServer((bind, port), socketserver.BaseRequestHandler)
    actual_port = srv.server_address[1]
    state = MockAirPlayState(name, actual_port, require_pin=pin)
    srv.RequestHandlerClass = make_handler(state, report_path)
    state.write_report(report_path)
    return srv, state


def main() -> int:
    ap = argparse.ArgumentParser(description="Mock AirPlay 2 / RAOP receiver with HAP SRP-6a")
    ap.add_argument("--bind", default="0.0.0.0")
    ap.add_argument("--port", type=int, default=17000)
    ap.add_argument("--name", default="Mock Apple TV")
    ap.add_argument("--pin", default="3939")
    ap.add_argument("--report", type=pathlib.Path, default=None)
    args = ap.parse_args()

    srv, state = start_server(args.bind, args.port, args.name, args.report, pin=args.pin)
    sys.stdout.write(json.dumps({"port": state.port, "name": state.name, "pin": state.require_pin}) + "\n")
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
