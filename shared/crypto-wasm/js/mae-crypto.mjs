// mae-crypto's WASM loader: synchronous, dependency-free, host-neutral.
// SPDX-License-Identifier: GPL-3.0-or-later
//
// The module's ABI (shared/crypto-wasm/src/lib.rs) is five exports over
// linear memory and one import, `mae_crypto_host.random_fill(ptr, len)`,
// which this loader backs with `crypto.getRandomValues`. No secure source
// is an error at load time, never a fallback. A request is a plain object
// (serialised with JSON.stringify), a response is parsed JSON, and an
// `{"ok": false}` response throws a MaeCryptoError carrying its `code`.
//
// The contract (operations, fields, codes, the backup format) is in
// docs/E2E_ENCRYPTION.md, "Browser key material", and mae-crypto.d.ts.

// A Map, not an object: `OPS['__proto__']` must not name an operation.
const OPS = new Map([
  ['version', 1],
  ['generate', 2],
  ['importSeed', 3],
  ['exportSeed', 4],
  ['forget', 5],
  ['keyInfo', 6],
  ['fingerprint', 7],
  ['checkChallenge', 8],
  ['signChallenge', 9],
  ['backupSeal', 10],
  ['backupOpen', 11],
  ['backupParams', 12],
  ['contentKeyGenerate', 13],
  ['contentSeal', 14],
  ['contentOpen', 15],
  ['contentWrap', 16],
  ['contentUnwrap', 17],
  ['signOp', 18],
  ['opCanonicalBytes', 19],
  ['verifyOp', 20],
  ['signManifestOp', 21],
  ['manifestOpCanonicalBytes', 22],
  ['signRollbackOp', 23],
  ['rollbackOpCanonicalBytes', 24],
]);

/**
 * The largest request, in UTF-8 bytes, the loader passes to the module:
 * 15,029,592, the daemon's default `max_message_bytes` (base64 of a
 * 10 MiB document plus 1 MiB). A `contentSeal` of a node at the daemon's
 * document limit (base64 plaintext, about 14 MB) fits; anything larger is
 * refused here with a RangeError, before the module is touched.
 */
export const MAX_REQUEST_BYTES = 15_029_592;

const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', { fatal: true });

/** An `{"ok": false}` response: `code` is the stable, machine-readable reason. */
export class MaeCryptoError extends Error {
  constructor(op, code, message) {
    super(`mae-crypto ${op}: ${message}`);
    this.name = 'MaeCryptoError';
    this.op = op;
    this.code = code;
  }
}

function hostRandom() {
  const c = globalThis.crypto;
  if (!c || typeof c.getRandomValues !== 'function') {
    throw new Error('mae-crypto needs crypto.getRandomValues');
  }
  return (view) => {
    // getRandomValues refuses more than 65536 bytes per call.
    for (let i = 0; i < view.length; i += 65536) {
      c.getRandomValues(view.subarray(i, Math.min(view.length, i + 65536)));
    }
  };
}

/**
 * Instantiates the module from its bytes (or a compiled module), synchronously.
 *
 * TEST ONLY: `randomFill` replaces the entropy source every key, salt and
 * nonce is drawn from. It is refused unless `dangerouslyReplaceEntropyForTests`
 * is `true` beside it, so it cannot be passed by accident; a production
 * loader never sets either.
 */
export function instantiate(bytes, { randomFill, dangerouslyReplaceEntropyForTests } = {}) {
  if (randomFill !== undefined && dangerouslyReplaceEntropyForTests !== true) {
    throw new Error(
      'mae-crypto: randomFill replaces the entropy source and is for tests only; ' +
        'it also needs dangerouslyReplaceEntropyForTests: true',
    );
  }
  const module = bytes instanceof WebAssembly.Module ? bytes : new WebAssembly.Module(bytes);
  const fill = randomFill ?? hostRandom();
  let memory = null;
  const imports = {
    mae_crypto_host: {
      random_fill(ptr, len) {
        try {
          fill(new Uint8Array(memory.buffer, ptr >>> 0, len >>> 0));
          return 0;
        } catch {
          return 1;
        }
      },
    },
  };
  const instance = new WebAssembly.Instance(module, imports);
  memory = instance.exports.memory;
  return new MaeCrypto(instance.exports);
}

/**
 * One module instance and the member keys it holds (by handle). A call
 * that throws for any reason other than an error response (a trap, the
 * host's stack running out) RETIRES the instance: its whole linear memory
 * is zeroed (the keys it held, and whatever the failed call left) and
 * every later call throws. It is not restarted behind the caller's back,
 * because a fresh instance holds none of the keys and reissues their
 * handles to new keys. `dispose()` retires it the same way on purpose.
 */
export class MaeCrypto {
  constructor(exports) {
    this.exports = exports;
    this.broken = null;
  }

  /** Runs operation `op` on a request string; returns the response string. */
  callRaw(op, request) {
    if (typeof request !== 'string') {
      throw new TypeError(`mae-crypto: a request must be a string, not ${typeof request}`);
    }
    const code = typeof op === 'string' ? OPS.get(op) : undefined;
    if (code === undefined) {
      throw new Error(`unknown operation ${typeof op === 'string' ? op : typeof op}`);
    }
    if (this.broken) {
      throw new Error(`mae-crypto instance retired: ${this.broken.message}`);
    }
    const input = encoder.encode(request);
    if (input.length > MAX_REQUEST_BYTES) {
      input.fill(0);
      throw new RangeError(`mae-crypto: a request is at most ${MAX_REQUEST_BYTES} bytes`);
    }
    const e = this.exports;
    try {
      // Pointers and lengths are u32: `>>> 0` reads them unsigned past 2 GiB.
      const ptr = e.mae_crypto_alloc(input.length) >>> 0;
      // Views are taken after every call into the module: memory may grow.
      new Uint8Array(e.memory.buffer, ptr, input.length).set(input);
      input.fill(0);
      const len = e.mae_crypto_call(code, ptr, input.length) >>> 0;
      try {
        const at = e.mae_crypto_result_ptr() >>> 0;
        return decoder.decode(new Uint8Array(e.memory.buffer, at, len));
      } finally {
        e.mae_crypto_result_free();
      }
    } catch (err) {
      this.retire(err);
      throw err;
    }
  }

  /** Zeroes the instance's memory, keys included, and refuses every later call. */
  dispose() {
    this.retire(new Error('disposed'));
  }

  retire(reason) {
    this.broken = reason;
    try {
      new Uint8Array(this.exports.memory.buffer).fill(0);
    } catch {
      // Nothing more can be done for memory the engine will not let us write.
    }
  }

  /** Runs `op` on a request object; returns the result, or throws. */
  call(op, request = {}) {
    const response = JSON.parse(this.callRaw(op, JSON.stringify(request)));
    if (!response.ok) throw new MaeCryptoError(op, response.code, response.error);
    return response.result;
  }

  version() { return this.call('version'); }

  // Member keys, by handle. The seed stays in the module; it leaves only
  // through exportSeed (an explicit export) or backupSeal.
  generate() { return this.call('generate'); }
  importSeed(seed) { return this.call('importSeed', { seed }); }
  exportSeed(key) { return this.call('exportSeed', { key }).seed; }
  forget(key) { return this.call('forget', { key }).forgotten; }
  keyInfo(key) { return this.call('keyInfo', { key }); }
  fingerprint(publicKey) { return this.call('fingerprint', { public_key: publicKey }).fingerprint; }

  // The identity-binding challenge: signed only if canonical, for this key,
  // unexpired and not too far off, and issued to the issuer and subject and
  // by the daemon (audience) stated here. `now` is unix seconds (default:
  // this host's clock).
  checkChallenge({ key, issuer, subject, audience, challenge, now = nowSeconds() }) {
    return this.call('checkChallenge', { key, issuer, subject, audience, challenge, now }).challenge;
  }
  signChallenge({ key, issuer, subject, audience, challenge, now = nowSeconds() }) {
    return this.call('signChallenge', { key, issuer, subject, audience, challenge, now });
  }

  // Signs a KB content op (ADR-036): the module builds the signed message
  // from these fields; the author is the key's own fingerprint. `epoch` is
  // decimal text (a random u64, beyond a JavaScript number), `base_sv` and
  // `update` base64, `issued_at` unix seconds (default: this host's clock).
  // The result is the header: the top-level params of `kb/node_update`, or
  // `params.content_header` of `sync/update`.
  signOp({ key, kb_id, node_id, base_sv, epoch, update, issued_at = nowSeconds() }) {
    return this.call('signOp', { key, kb_id, node_id, base_sv, epoch, issued_at, update });
  }

  // The exact bytes a content op signs (ADR-036 D1), for a key held OUTSIDE
  // the module, such as a non-extractable WebCrypto Ed25519 key (ADR-098
  // Amendment 2). The author is named by its public key; its fingerprint is
  // derived, never claimed. Sign `canonical` (base64) with
  // crypto.subtle.sign('Ed25519', key, bytes), then send the returned header
  // fields (without `canonical`) plus `sig`, as signOp's result is sent.
  opCanonicalBytes({ kb_id, node_id, base_sv, author_pubkey, epoch, update, issued_at = nowSeconds() }) {
    return this.call('opCanonicalBytes', { kb_id, node_id, base_sv, author_pubkey, epoch, issued_at, update });
  }

  // Whether `sig` is the author's signature over the op, as the daemon checks
  // it: `true` or `false`. A malformed request throws, as signOp's does.
  verifyOp({ kb_id, node_id, base_sv, author_pubkey, epoch, update, issued_at, sig, author }) {
    const req = { kb_id, node_id, base_sv, author_pubkey, epoch, issued_at, update, sig };
    if (author !== undefined) req.author = author;
    return this.call('verifyOp', req).valid;
  }

  // A node-list change (ADR-036 Amendment 2): add a node to a KB, retitle it
  // (an add of an existing node), or remove it, signed with the held key. The
  // module builds the signed bytes ('maemanifest/v1') from these fields and
  // refuses a NUL in any of them. Send the result's fields as the params of
  // `kb/collection_node_add` or `kb/collection_node_remove`.
  signManifestOp({ key, kb_id, node_id, action, title = '', epoch, issued_at = nowSeconds() }) {
    return this.call('signManifestOp', { key, kb_id, node_id, action, title, epoch, issued_at });
  }

  // The exact bytes a node-list change signs, for a key held outside the
  // module. Sign `canonical` and send the other fields plus `sig`.
  manifestOpCanonicalBytes({ kb_id, node_id, action, title = '', author_pubkey, epoch, issued_at = nowSeconds() }) {
    return this.call('manifestOpCanonicalBytes', { kb_id, node_id, action, title, author_pubkey, epoch, issued_at });
  }

  // A request to restore version `seq` of a node (ADR-116 Amendment 2),
  // made with `base_seq` as the latest version seen, signed with the held
  // key. The module builds the signed bytes ('maerollback/v1') itself. Send
  // the result's fields as the params of `kb/history.rollback`; the daemon
  // accepts it within five minutes of `issued_at`, and only while `base_seq`
  // is still the latest version.
  signRollbackOp({ key, kb_id, node_id, seq, base_seq, epoch, issued_at = nowSeconds() }) {
    return this.call('signRollbackOp', { key, kb_id, node_id, seq, base_seq, epoch, issued_at });
  }

  // The exact bytes a restore request signs, for a key held outside the
  // module. Sign `canonical` and send the other fields plus `sig`.
  rollbackOpCanonicalBytes({ kb_id, node_id, seq, base_seq, author_pubkey, epoch, issued_at = nowSeconds() }) {
    return this.call('rollbackOpCanonicalBytes', { kb_id, node_id, seq, base_seq, author_pubkey, epoch, issued_at });
  }

  // The key backup (envelope v1). The module NFC-normalises the passphrase
  // itself (as a native caller does), so it is passed as typed.
  backupSeal({ key, passphrase, kdf }) {
    const req = { key, passphrase };
    if (kdf !== undefined) req.kdf = kdf;
    return this.call('backupSeal', req).envelope;
  }
  backupOpen({ envelope, passphrase }) {
    return this.call('backupOpen', { envelope, passphrase });
  }
  backupParams(envelope) { return this.call('backupParams', { envelope }); }

  // ADR-037 content crypto (for later use): base64 in, base64 out.
  contentKeyGenerate() { return this.call('contentKeyGenerate').content_key; }
  contentSeal(contentKey, plaintext) {
    return this.call('contentSeal', { content_key: contentKey, plaintext }).sealed;
  }
  contentOpen(contentKey, sealed) {
    return this.call('contentOpen', { content_key: contentKey, sealed }).plaintext;
  }
  contentWrap(contentKey, wrapPublic) {
    return this.call('contentWrap', { content_key: contentKey, wrap_public: wrapPublic }).wrapped;
  }
  contentUnwrap(key, wrapped) {
    return this.call('contentUnwrap', { key, wrapped }).content_key;
  }

  /** Bytes the module has allocated and not freed (for leak checks). */
  liveBytes() { return this.exports.mae_crypto_live_bytes() >>> 0; }
}

function nowSeconds() {
  return Math.floor(Date.now() / 1000);
}
