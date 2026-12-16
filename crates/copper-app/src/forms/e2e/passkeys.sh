#!/usr/bin/env bash
# Bitwarden passkeys end to end on the devbox (headless weston from bin/dbx):
#   a private session D-Bus + gnome-keyring-daemon (empty password), the
#   passkeys relying party (passkeys.html) served over HTTP on localhost, the
#   Bitwarden mock CLI seeded with one synthetic P-256 passkey for localhost
#   (passkeys_state.py, a fresh key per run), then `copper` with
#   COPPER_SELFTEST=forms COPPER_FORMS_PHASE=passkeys.
#
#   DBX_REMOTE_DIR=... bin/dbx crates/copper-app/src/forms/e2e/passkeys.sh [out dir]
#
# COPPER_BIN: the binary (default target/debug/copper). WebKit's sandbox is
# off for the run (WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1, as CI's
# WebKitGTK tests), so a checkout without its own AppArmor userns profile
# runs too; the page is a local fixture.
#
# Never touches the user's keyring, config or data: HOME, XDG_* and the bus
# are all private to the run.
set -euo pipefail
REPO=$(cd "$(dirname "$0")/../../../../.." && pwd)
OUT=${1:-/tmp/copper-passkeys-e2e/out}
W=/tmp/copper-passkeys-e2e
E2E="$REPO/crates/copper-app/src/forms/e2e"

cleanup() {
  [ -n "${HTTP_PID:-}" ] && kill "$HTTP_PID" 2>/dev/null || true
  [ -n "${KEYRING_PID:-}" ] && kill "$KEYRING_PID" 2>/dev/null || true
  [ -n "${BUS_PID:-}" ] && kill "$BUS_PID" 2>/dev/null || true
}
trap cleanup EXIT

rm -rf "$W"
mkdir -p "$W"/{site,home,run,config,data,mock} "$OUT"
chmod 700 "$W/run"
rm -f "$OUT"/*.png "$OUT"/result-*.json

# — the relying party —
cp "$E2E/passkeys.html" "$W/site/passkeys.html"
PORT=$(python3 -c "import socket; s=socket.socket(); s.bind(('127.0.0.1', 0)); print(s.getsockname()[1])")

# — Bitwarden: the mock CLI, with a passkey for localhost —
export COPPER_BW_PATH="$REPO/crates/copper-creds/tests/fixtures/bw-mock/bw"
export BW_MOCK_STATE="$W/mock/state.json"
python3 "$E2E/passkeys_state.py" "$COPPER_BW_PATH" "$BW_MOCK_STATE" "$W/site" "$PORT"
export COPPER_OP_PATH=/nonexistent

python3 -m http.server "$PORT" --bind 127.0.0.1 --directory "$W/site" >"$W/http.log" 2>&1 &
HTTP_PID=$!
for _ in $(seq 1 50); do curl -sf "http://127.0.0.1:$PORT/passkeys.html" >/dev/null && break; sleep 0.1; done

# — a private Secret Service (Copper may look at it; nothing is kept there) —
BUS_ADDR=$(dbus-daemon --session --fork --print-address=1 --print-pid=3 \
  --address="unix:path=$W/run/bus" 3>"$W/run/bus.pid")
BUS_PID=$(cat "$W/run/bus.pid")
export DBUS_SESSION_BUS_ADDRESS="$BUS_ADDR"
export HOME="$W/home" XDG_DATA_HOME="$W/data" XDG_CONFIG_HOME="$W/config"
printf '\n' | env -i PATH="$PATH" HOME="$HOME" XDG_RUNTIME_DIR="$W/run" \
  XDG_DATA_HOME="$HOME/.local/share" DBUS_SESSION_BUS_ADDRESS="$BUS_ADDR" \
  gnome-keyring-daemon --foreground --unlock --components=secrets >"$W/keyring.log" 2>&1 &
KEYRING_PID=$!
for _ in $(seq 1 100); do
  if dbus-send --session --print-reply --dest=org.freedesktop.DBus /org/freedesktop/DBus \
      org.freedesktop.DBus.NameHasOwner string:org.freedesktop.secrets 2>/dev/null | grep -q 'boolean true'; then
    break
  fi
  sleep 0.1
done

# — Copper —
export COPPER_WORLD=passkeys-e2e COPPER_SELFTEST=forms COPPER_FORMS_PHASE=passkeys
export COPPER_FORMS_BASE="http://localhost:$PORT/" COPPER_FORMS_OUT="$OUT"
export WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1
export RUST_LOG=${RUST_LOG:-copper_shell_core=info}
set +e
timeout 300 "${COPPER_BIN:-$REPO/target/debug/copper}" 2>"$W/copper.log"
CODE=$?
set -e
grep -E '^(PASS|FAIL)|selftest|screenshot|passkey' "$W/copper.log" || true

# — what the run left: the counter written back, no key on a command line or in the log —
python3 - "$BW_MOCK_STATE" <<'PY'
import json, sys
st = json.load(open(sys.argv[1]))
for item in st["items"]:
    for c in (item.get("login") or {}).get("fido2Credentials") or []:
        print("vault passkey:", item["id"], c["rpId"], c.get("userName"), "counter", c.get("counter"),
              "discoverable", c.get("discoverable"))
PY
KEYS=$(python3 -c "import json,sys; st=json.load(open(sys.argv[1])); print('\n'.join(c['keyValue'] for i in st['items'] for c in ((i.get('login') or {}).get('fido2Credentials') or [])))" "$BW_MOCK_STATE")
LEAK=0
while IFS= read -r k; do
  [ -z "$k" ] && continue
  if grep -qF -- "$k" "$W/mock/calls.log" "$W/copper.log"; then LEAK=1; fi
done <<<"$KEYS"
unset KEYS
echo "key in calls.log or copper.log: $([ "$LEAK" = 0 ] && echo no || echo YES)"
echo "copper exit: $CODE"
[ "$CODE" -eq 0 ] && [ "$LEAK" -eq 0 ]
