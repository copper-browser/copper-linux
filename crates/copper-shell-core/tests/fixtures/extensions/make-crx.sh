#!/usr/bin/env bash
# Makes the test CRX3 + CRX2 (and their id) the extensions tests read.
# Needs python3 and openssl. Run here: ./make-crx.sh
set -euo pipefail
cd "$(dirname "$0")"
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
openssl genrsa -out "$tmp/key.pem" 2048 2>/dev/null
openssl rsa -in "$tmp/key.pem" -pubout -outform DER -out "$tmp/pub.der" 2>/dev/null
python3 - "$tmp" <<'PY'
import hashlib, io, struct, subprocess, sys, zipfile
tmp = sys.argv[1]
z = io.BytesIO()
with zipfile.ZipFile(z, "w", zipfile.ZIP_DEFLATED) as f:
    f.writestr("manifest.json", '{"manifest_version":3,"name":"__MSG_appName__","default_locale":"en",'
               '"version":"1.2.3","description":"A test.","action":{"default_popup":"popup.html"},'
               '"options_page":"options.html","permissions":["tabs","storage"],'
               '"host_permissions":["https://example.com/*"],"icons":{"16":"i16.png","128":"i128.png"}}')
    f.writestr("_locales/en/messages.json", '{"appName":{"message":"Copper test"}}')
    f.writestr("popup.html", "<p>popup</p>" * 50)
    f.writestr("lib/", "")
    f.writestr("lib/a.js", "console.log(1)")
    f.writestr("plain.txt", "stored", compress_type=zipfile.ZIP_STORED)
zipb = z.getvalue()
pub = open(f"{tmp}/pub.der", "rb").read()
crx_id = hashlib.sha256(pub).digest()[:16]
def letters(b): return "".join(chr(97 + (x >> 4)) + chr(97 + (x & 15)) for x in b)
def varint(n):
    out = b""
    while True:
        b = n & 0x7f; n >>= 7
        out += bytes([b | (0x80 if n else 0)])
        if not n: return out
def field(num, data): return varint(num << 3 | 2) + varint(len(data)) + data
def sign(msg, alg):
    open(f"{tmp}/msg", "wb").write(msg)
    return subprocess.check_output(["openssl", "dgst", f"-{alg}", "-sign", f"{tmp}/key.pem", f"{tmp}/msg"])
signed = field(1, crx_id)
msg = b"CRX3 SignedData\x00" + struct.pack("<I", len(signed)) + signed + zipb
proof = field(1, pub) + field(2, sign(msg, "sha256"))
header = field(2, proof) + field(10000, signed)
open("test.crx", "wb").write(b"Cr24" + struct.pack("<II", 3, len(header)) + header + zipb)
sig2 = sign(zipb, "sha1")
open("test2.crx", "wb").write(b"Cr24" + struct.pack("<III", 2, len(pub), len(sig2)) + pub + sig2 + zipb)
open("test.id", "w").write(letters(crx_id) + "\n")
PY
