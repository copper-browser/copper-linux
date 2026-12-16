// from Sources/Search/Fork/Passkeys/Passkeys.swift:38 Passkeys.script
// user script: document start, main frame, page world (only while Bitwarden passkeys are on).
// Copper's page authenticator on Linux and Windows: `PublicKeyCredential` and
// `navigator.credentials.create/get` for WebAuthn requests, answered by Copper
// with the passkeys in the Bitwarden vault. A request goes to the copperPasskeys
// handler; the answer comes back through `window.__copperPasskeysAnswer(id, result)`
// (forms/passkeys_answer.js, run only while the document is still of the
// request's origin). `fallback` (Windows): what Copper doesn't answer goes to the
// engine's own navigator.credentials, kept from before this replaced it.
// Only an error's name reaches the page (NotAllowedError, standard wording).
function ({ fallback, token }) {
  if (window.__copperPasskeys || !window.isSecureContext) return;
  try { Object.defineProperty(window, '__copperPasskeys', { value: true }); } catch (_) { return; }

  function native(fn) {
    try { return typeof fn === 'function' && /\{\s*\[native code\]\s*\}\s*$/.test(Function.prototype.toString.call(fn)); }
    catch (_) { return false; }
  }

  // The engine's own methods, kept before anything replaces them: a request
  // Copper doesn't answer (Windows), and every non-WebAuthn one, goes there.
  var engine = navigator.credentials;
  var engineProto = engine && Object.getPrototypeOf(engine);
  var originalCreate = engine && (engineProto && native(engineProto.create) ? engineProto.create : engine.create);
  var originalGet = engine && (engineProto && native(engineProto.get) ? engineProto.get : engine.get);

  function b64(bytes) {
    var a = new Uint8Array(bytes), s = '';
    for (var i = 0; i < a.length; i += 0x8000) {
      s += String.fromCharCode.apply(null, a.subarray(i, Math.min(i + 0x8000, a.length)));
    }
    return btoa(s).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/g, '');
  }
  function bytes(text) {
    var s = String(text || '').replace(/-/g, '+').replace(/_/g, '/');
    while (s.length % 4) s += '=';
    var raw = atob(s), out = new Uint8Array(raw.length);
    for (var i = 0; i < raw.length; i++) out[i] = raw.charCodeAt(i);
    return out.buffer;
  }
  function isBytes(value) {
    return value instanceof ArrayBuffer || (value && ArrayBuffer.isView(value));
  }
  function view(value) {
    return value instanceof ArrayBuffer ? value : value.buffer.slice(value.byteOffset, value.byteOffset + value.byteLength);
  }
  function jsonValue(value) {
    if (isBytes(value)) return b64(view(value));
    if (Array.isArray(value)) return value.map(jsonValue);
    if (!value || typeof value !== 'object') return value;
    var out = {};
    Object.keys(value).forEach(function (key) { out[key] = jsonValue(value[key]); });
    return out;
  }
  function domError(name, message) {
    try { return new DOMException(message || name, name); }
    catch (_) { var e = new Error(message || name); e.name = name; return e; }
  }
  // Why Copper refused (which accounts exist, whether the vault is locked,
  // what bw said) would fingerprint the person's vault to any site: only the
  // error's name, with the standard wording, reaches the page.
  var messages = {
    NotAllowedError: 'The operation either timed out or was not allowed. See: https://www.w3.org/TR/webauthn-2/#sctn-privacy-considerations-client.',
    InvalidStateError: 'The authenticator was previously registered.',
    NotSupportedError: 'The operation is not supported.',
    SecurityError: 'The operation is insecure.',
    AbortError: 'The operation was aborted'
  };
  function failure(name) {
    name = messages[name] ? name : 'NotAllowedError';
    return domError(name, messages[name]);
  }

  // WebAuthn's classes: the engine's own when it has them (WebView2), so
  // `instanceof` checks pass; stand-ins of the same names where it has none
  // (WebKitGTK without WebAuthn).
  function stand(name, parent) {
    var make = function () { throw new TypeError('Illegal constructor'); };
    make.prototype = Object.create(parent ? parent.prototype : Object.prototype);
    Object.defineProperty(make.prototype, 'constructor', { value: make, configurable: true, writable: true });
    Object.defineProperty(make.prototype, Symbol.toStringTag, { value: name, configurable: true });
    Object.defineProperty(make, 'name', { value: name });
    return make;
  }
  function have(name, parent) {
    var existing = window[name];
    if (typeof existing === 'function' && existing.prototype) return existing;
    var made = stand(name, parent);
    try { Object.defineProperty(window, name, { value: made, configurable: true, writable: true }); } catch (_) {}
    return made;
  }
  var Credential = have('Credential');
  var Response = have('AuthenticatorResponse');
  var Classes = {
    PublicKeyCredential: have('PublicKeyCredential', Credential),
    AuthenticatorAttestationResponse: have('AuthenticatorAttestationResponse', Response),
    AuthenticatorAssertionResponse: have('AuthenticatorAssertionResponse', Response)
  };

  function shaped(prototype, fields) {
    var item = Object.create(prototype), props = {};
    Object.keys(fields).forEach(function (key) {
      props[key] = { value: fields[key], enumerable: typeof fields[key] !== 'function', configurable: true, writable: true };
    });
    Object.defineProperties(item, props);
    return item;
  }
  function publicCredential(id, response, extensions) {
    var item = shaped(Classes.PublicKeyCredential.prototype, {
      id: id, rawId: bytes(id), type: 'public-key', response: response, authenticatorAttachment: 'platform',
      getClientExtensionResults: function () { return extensions || {}; },
      toJSON: function () {
        return { id: item.id, rawId: b64(item.rawId), type: item.type,
                 response: response && response.toJSON ? response.toJSON() : {},
                 authenticatorAttachment: item.authenticatorAttachment,
                 clientExtensionResults: extensions || {} };
      }
    });
    return item;
  }
  function attestation(result, requested) {
    var response = shaped(Classes.AuthenticatorAttestationResponse.prototype, {
      clientDataJSON: bytes(result.clientDataJSON),
      attestationObject: bytes(result.attestationObject),
      getTransports: function () { return ['internal']; },
      getAuthenticatorData: function () { return bytes(result.authenticatorData); },
      getPublicKey: function () { return result.publicKey ? bytes(result.publicKey) : null; },
      getPublicKeyAlgorithm: function () { return -7; },
      toJSON: function () {
        return { clientDataJSON: b64(this.clientDataJSON), attestationObject: b64(this.attestationObject),
                 transports: ['internal'], authenticatorData: result.authenticatorData,
                 publicKey: result.publicKey || null, publicKeyAlgorithm: -7 };
      }
    });
    var extensions = requested && requested.extensions && requested.extensions.credProps
      ? { credProps: { rk: true } } : {};
    return publicCredential(result.id, response, extensions);
  }
  function assertion(result) {
    var response = shaped(Classes.AuthenticatorAssertionResponse.prototype, {
      clientDataJSON: bytes(result.clientDataJSON),
      authenticatorData: bytes(result.authenticatorData),
      signature: bytes(result.signature),
      userHandle: result.userHandle ? bytes(result.userHandle) : null,
      toJSON: function () {
        return { clientDataJSON: b64(this.clientDataJSON), authenticatorData: b64(this.authenticatorData),
                 signature: b64(this.signature), userHandle: this.userHandle ? b64(this.userHandle) : null };
      }
    });
    return publicCredential(result.id, response, {});
  }

  // Requests waiting for Copper's answer, by id.
  var waiting = {};
  Object.defineProperty(window, '__copperPasskeysAnswer', {
    value: function (id, result) {
      var done = waiting[id];
      if (!done) return false;
      delete waiting[id];
      done(result);
      return true;
    }
  });
  if (window.addEventListener) window.addEventListener('pagehide', function () {
    Object.keys(waiting).forEach(function (id) { var done = waiting[id]; delete waiting[id]; done({ error: 'AbortError' }); });
  });

  function port() {
    var w = window.webkit, h = w && w.messageHandlers;
    return h && h.copperPasskeys;
  }
  function requestId() {
    var a = new Uint8Array(12);
    crypto.getRandomValues(a);
    return b64(a);
  }
  function viaEngine(kind, options) {
    var original = kind === 'create' ? originalCreate : originalGet;
    if (!original) return Promise.reject(failure(options && options.publicKey ? 'NotAllowedError' : 'NotSupportedError'));
    return original.call(engine, options);
  }
  function aborted(signal, reject) {
    if (signal) signal.addEventListener('abort', function () { reject(failure('AbortError')); }, { once: true });
  }

  function call(kind, options) {
    var p = options && options.publicKey;
    if (!p) return viaEngine(kind, options);
    if (options.signal && options.signal.aborted) return Promise.reject(failure('AbortError'));
    if (options.mediation === 'conditional') {
      // Vault passkeys are not listed under a sign-in box. Windows' own list
      // takes it; here it waits until the site lets it go.
      if (fallback) return viaEngine(kind, options);
      if (kind !== 'get') return Promise.reject(failure('NotSupportedError'));
      return new Promise(function (_, reject) { aborted(options.signal, reject); });
    }
    var message = port();
    if (!message) return fallback ? viaEngine(kind, options) : Promise.reject(failure('NotAllowedError'));
    var payload = jsonValue(p);
    payload.kind = kind;
    // Creation uses rp.id; assertion uses rpId; the host when there is neither.
    payload.rpId = (kind === 'create' ? p.rp && p.rp.id : p.rpId) || location.hostname;
    payload.mediation = options.mediation || '';
    payload.origin = location.origin;
    payload.token = token;
    var id = payload.requestId = requestId();
    var answered = new Promise(function (resolve) { waiting[id] = resolve; });
    try { message.postMessage(payload); }
    catch (_) { delete waiting[id]; return fallback ? viaEngine(kind, options) : Promise.reject(failure('NotAllowedError')); }
    var reply = answered.then(function (result) {
      if (result && result.error === 'Fallthrough' && fallback) return viaEngine(kind, options);
      if (!result || result.error) throw failure(result && result.error);
      return kind === 'create' ? attestation(result, p) : assertion(result);
    });
    if (options.signal) {
      reply = Promise.race([reply, new Promise(function (_, reject) {
        aborted(options.signal, function (e) { delete waiting[id]; reject(e); });
      })]);
    }
    return reply;
  }

  var create = function create(options) { return call('create', options); };
  var get = function get(options) { return call('get', options); };

  if (engine) {
    [engine, engineProto].forEach(function (where) {
      if (!where) return;
      try { Object.defineProperty(where, 'create', { value: create, configurable: true, writable: true }); } catch (_) {}
      try { Object.defineProperty(where, 'get', { value: get, configurable: true, writable: true }); } catch (_) {}
    });
  } else {
    // No navigator.credentials in this engine build: one of Copper's.
    var Container = have('CredentialsContainer');
    var container = Object.create(Container.prototype);
    [['create', create], ['get', get],
     ['store', function store() { return Promise.reject(failure('NotSupportedError')); }],
     ['preventSilentAccess', function preventSilentAccess() { return Promise.resolve(); }]
    ].forEach(function (pair) {
      try { Object.defineProperty(Container.prototype, pair[0], { value: pair[1], configurable: true, writable: true }); } catch (_) {}
    });
    try {
      Object.defineProperty(Object.getPrototypeOf(navigator), 'credentials', {
        get: function () { return container; }, configurable: true, enumerable: true
      });
    } catch (_) {}
  }

  // Windows keeps its own answers (Windows Hello is there); here Copper is
  // the only authenticator, with no list under the box.
  if (!fallback) {
    var statics = {
      isUserVerifyingPlatformAuthenticatorAvailable: function () { return Promise.resolve(true); },
      isConditionalMediationAvailable: function () { return Promise.resolve(false); },
      getClientCapabilities: function () { return Promise.resolve({
        conditionalCreate: false, conditionalGet: false, hybridTransport: false,
        passkeyPlatformAuthenticator: true, userVerifyingPlatformAuthenticator: true,
        relatedOrigins: false, signalAllAcceptedCredentials: false,
        signalCurrentUserDetails: false, signalUnknownCredential: false
      }); },
      parseCreationOptionsFromJSON: function (value) {
        var out = Object.assign({}, value || {});
        if (out.challenge) out.challenge = bytes(out.challenge);
        if (out.user) out.user = Object.assign({}, out.user, { id: bytes(out.user.id) });
        if (out.excludeCredentials) out.excludeCredentials = out.excludeCredentials.map(function (c) {
          return Object.assign({}, c, { id: bytes(c.id) });
        });
        return out;
      },
      parseRequestOptionsFromJSON: function (value) {
        var out = Object.assign({}, value || {});
        if (out.challenge) out.challenge = bytes(out.challenge);
        if (out.allowCredentials) out.allowCredentials = out.allowCredentials.map(function (c) {
          return Object.assign({}, c, { id: bytes(c.id) });
        });
        return out;
      }
    };
    Object.keys(statics).forEach(function (key) {
      try { Object.defineProperty(Classes.PublicKeyCredential, key, { value: statics[key], configurable: true, writable: true }); } catch (_) {}
    });
  }
}
