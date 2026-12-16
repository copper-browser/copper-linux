# Bitwarden passkeys

WebKitGTK has no WebAuthn, so out of the box a site that offers a passkey
falls back to a password in Copper for Linux. **Settings › Passwords ›
Bitwarden › Bitwarden passkeys** (off by default; settings key
`bitwarden.passkeys`, never synced) makes Copper its own authenticator for the
passkeys kept in your Bitwarden vault, the way the Mac does
(Copper for macOS `docs/passkeys.md`, *Bitwarden passkeys*). Copper for
Windows shares this code (below).

## What it does

- **Signing in.** When a site asks for a passkey, Copper looks in the
  unlocked Bitwarden vault (`login.fido2Credentials`, read through the `bw`
  CLI Copper already uses) for passkeys whose relying party is exactly the
  one asked for. A site that lists the passkeys it knows
  (`allowCredentials`) gets only those; a site that leaves the choice to the
  authenticator gets only passkeys marked *discoverable*. Before anything is
  signed, a sheet names the site and the account — *Sign in to example.com
  with your Bitwarden passkey (ada)* — with Cancel and Sign In; several
  passkeys for the site are a chooser, one button per account. Only then is
  the key read (`bw get item`), the assertion signed (ES256, user present and
  verified) and the page answered.
- **New passkeys.** A site that creates a passkey while Bitwarden is
  unlocked gets one saved to Bitwarden, after a sheet *Save a passkey for
  example.com in Bitwarden (ada)*. It joins your personal login for the same
  account when that login has no passkey yet (Bitwarden keeps one per login),
  otherwise a new login named after the site is made. It is written in
  Bitwarden's own shape — a version-4 GUID credential id, the key as
  base64url PKCS#8, `counter` "0", `discoverable` "true" — so the Bitwarden
  apps and extension use it too, and the save stands only once a fresh read
  of the vault shows it. With Bitwarden locked, a create is refused: there
  is no other place to keep a passkey on Linux.
- **Counters.** A passkey whose counter is 0 (what Bitwarden writes) signs
  with 0 and the item is left alone. A non-zero counter is advanced, stopping
  at the top rather than wrapping, and written back with `bw edit item` (the
  item on stdin) before the site gets its answer. If a write-back ever leaves
  the item without its passkey, Copper puts it back once and stops counter
  writes to that item.
- **Only ES256.** Bitwarden makes only ECDSA P-256 passkeys; anything else in
  the vault is left out.
- **Copper is the only authenticator** while the switch is on: there is no
  WebAuthn underneath to fall back to. A sign-in box's passkey autofill
  (`mediation: "conditional"`) shows nothing and waits until the site lets it
  go; `PublicKeyCredential.isConditionalMediationAvailable()` answers false.
- **What a site learns.** A refused request — no passkey, Bitwarden locked,
  you pressed Cancel, `bw` failed — reaches the page as a bare
  `NotAllowedError` with the standard wording, never why. The reason goes to
  Copper's log (`RUST_LOG=copper_shell_core=info`), which never carries a key.
- **Pages pick it up when they load.** Turning the switch on or off applies
  to the next page load of each tab.

## Keys in memory

The unlocked cache keeps each passkey's metadata only (site, account,
credential id, counter, discoverable), never its key. The key is read from
`bw get item` at the moment a sign-in was chosen and confirmed, signed with in
memory (the `p256` crate), and every buffer Copper holds of it — `bw`'s
answer, the parsed key string, the decoded PKCS#8 — is overwritten before the
site gets its answer. `bw list items` returns every passkey's key on each cache
refresh; that buffer and the key strings parsed from it are overwritten once
read, and so are `bw edit`/`bw create` answers. Nothing writes a key to a log,
a reply or disk.

## Agents

Agents don't use passkeys here yet. A passkey request from a tab that isn't
the one in front, on screen — a tab an agent works in the background — is
refused, because nobody is there to confirm it. (The Mac's
`browser_sign_in what=passkey` and its shared-with-agents rule are not ported.)
An agent driving the tab in front gets the same sheet you would, for you to
answer.

## How it is built

- `copper-creds`: `passkey` (client data, authenticator data, the `none`
  attestation and COSE key in CBOR, credential ids as Bitwarden writes them,
  ES256 signing and key making) and `bitwarden::passkeys` (reading, matching,
  signing with the counter rule, saving).
- `copper-pagejs`: `forms/passkeys.js`, the page script (from the Mac's
  `Passkeys.script`): `PublicKeyCredential` and `navigator.credentials`
  posting to the `copperPasskeys` handler, document start, main frame only,
  installed only while the switch is on. Each request carries the page
  load's own token and its origin; the answer goes back through
  `forms/passkeys_answer.js`, run only while the document is still of that
  origin.
- `copper-shell-core`: `forms::passkeys`, the lane — the relying party must
  be the page's host or a parent within its registrable domain, on https (or
  http on this computer); one request at a time per tab; the person's check
  through `FormsUi::ask_passkey`.
- `copper-app`: `forms::passkey`, the GTK sheet, and the switch in the
  Bitwarden card.

## Testing

- `cargo test -p copper-creds`: the signer (an assertion verifies against
  the public key; authenticator data, attestation and client data shapes;
  relying-party rules), matching (exact relying party, the site's list or
  discoverable ones), and `tests/bw_passkeys.rs` against the `bw` mock
  (counter 0 left alone, a non-zero counter advanced and written back on
  stdin, new passkeys saved in Bitwarden's shape and signing).
- `crates/copper-app/src/forms/e2e/passkeys.sh` (on the devbox, through
  `bin/dbx`): Copper with the switch off (nothing injected), then on, against
  a localhost relying party that checks every answer with WebCrypto — the
  vault passkey after the sheet, Cancel, a new passkey saved and then picked
  from the chooser, a tab behind refused, the Settings row and its search
  words — with a synthetic key in the `bw` mock, and no key in `bw`'s
  argv or Copper's log.

## Windows

Copper for Windows uses the same lane with
`FormsUi::PASSKEY_FALLBACK = true`: WebView2 has its own WebAuthn and Windows
Hello, so the page script keeps the engine's `navigator.credentials` before
replacing it, and everything Copper doesn't answer (no vault passkey, Bitwarden
locked, a passkey autofill request, *Use Another Passkey*) goes there. The
check before a vault passkey is Windows Hello when the computer has it, else
Copper's own question.
