// from Sources/Search/Fork/Passkeys/Passkeys.swift:842 PasskeyRelay.userContentController
// Hand Copper's answer to the passkey request `id` waiting in forms/passkeys.js;
// run pinned to the request's origin (`Call::at`). `true` when it was still waiting.
({ id, result }) => {
  var answer = window.__copperPasskeysAnswer;
  return typeof answer === 'function' ? !!answer(id, result) : false;
}
