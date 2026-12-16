#!/usr/bin/env python3
"""The Bitwarden mock's state for the passkeys run: the mock's seed plus a
login for localhost carrying one synthetic ES256 passkey (a fresh P-256 key
made with openssl for this run, counter 5, discoverable), and the page's
copy of what a relying party keeps: the credential id and the public key.

    passkeys_state.py <bw-mock script> <state.json> <site dir> <port>

Synthetic data only; the key never leaves the scratch folder.
"""
import base64
import importlib.machinery
import importlib.util
import json
import os
import subprocess
import sys
import uuid


def b64url(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


loader = importlib.machinery.SourceFileLoader("bwmock", sys.argv[1])
spec = importlib.util.spec_from_loader("bwmock", loader)
mock = importlib.util.module_from_spec(spec)
loader.exec_module(mock)
state_path, site, port = sys.argv[2], sys.argv[3], sys.argv[4]
work = os.path.dirname(state_path)

pem = os.path.join(work, "passkey.pem")
subprocess.run(["openssl", "genpkey", "-algorithm", "EC", "-pkeyopt", "ec_paramgen_curve:P-256", "-pkeyopt", "ec_param_enc:named_curve",
                "-out", pem], check=True, capture_output=True)
pkcs8 = subprocess.run(["openssl", "pkcs8", "-topk8", "-nocrypt", "-in", pem, "-outform", "DER"],
                       check=True, capture_output=True).stdout
spki = subprocess.run(["openssl", "pkey", "-in", pem, "-pubout", "-outform", "DER"],
                      check=True, capture_output=True).stdout
os.remove(pem)

guid = uuid.uuid4()
st = mock.seed()
st["items"].append({
    "id": "i-passkey", "type": 1, "name": "Passkey E2E", "folderId": None, "notes": None,
    "login": {"username": "ann@example.com", "password": None, "totp": None,
              "uris": [{"uri": "http://localhost:%s/" % port, "match": None}],
              "fido2Credentials": [{
                  "credentialId": str(guid), "keyType": "public-key", "keyAlgorithm": "ECDSA",
                  "keyCurve": "P-256", "keyValue": b64url(pkcs8), "rpId": "localhost",
                  "rpName": "Passkey E2E", "userHandle": b64url(b"ann-handle"),
                  "userName": "ann@example.com", "userDisplayName": "Ann", "counter": "5",
                  "discoverable": "true", "creationDate": "2026-12-01T00:00:00.000Z"}]},
})
with open(state_path, "w") as f:
    json.dump(st, f, indent=1)
with open(os.path.join(site, "pk.json"), "w") as f:
    json.dump({"credentialId": b64url(guid.bytes), "publicKey": b64url(spki),
               "userHandle": b64url(b"ann-handle")}, f)
