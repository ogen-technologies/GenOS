import initialize, { WasmCipher, WasmVault, abiVersion, suiteId } from './gen_cypher_wasm.js';

export const VERSION = 3;
export const SUITE_ID = 0x0305;
export const limits = Object.freeze({
  messageBytes: 16 * 1024 * 1024, contextBytes: 64 * 1024,
  filePlaintextBytes: 16 * 1024 * 1024, fileEnvelopeBytes: 32 * 1024 * 1024,
  fileAadBytes: 60 * 1024, defaultFileChunkBytes: 2 * 1024,
});
export const MaterialUsage = Object.freeze({
  MlKem768Private: 1, MlDsa65Private: 2, SharedSecret: 3, KdfSecret: 4,
  XgenK512: 5, SealingKey: 6, KdfSecret32: 7, MacKey: 8, SasKey: 9,
});

let initializing, selectedSource, ready = false, poisoned = false;
const INTERNAL = Symbol('owned Rust resource');
const EMPTY = new Uint8Array(0);

function error(code) {
  const value = new Error(code);
  value.name = 'GenCypherError';
  value.code = code;
  return value;
}
function live() {
  if (poisoned) throw error('E_WASM_FAILED');
  if (!ready) throw error('E_NOT_INITIALIZED');
}
function isTrap(cause) {
  return typeof globalThis.WebAssembly?.RuntimeError === 'function'
    && cause instanceof globalThis.WebAssembly.RuntimeError;
}
function invoke(operation) {
  live();
  try { return operation(); }
  catch (cause) {
    if (isTrap(cause)) {
      // Abort/trap can bypass Rust destructors. Do not reuse this instance or
      // retry through another cipher implementation; the worker must be reset.
      poisoned = true;
      throw error('E_WASM_FAILED');
    }
    if (cause?.name === 'GenCypherError' && /^E_[A-Z_]+$/.test(cause.message)) {
      throw error(cause.message);
    }
    throw cause;
  }
}
function bytes(input, max, optional = false) {
  if (optional && input == null) return undefined;
  try {
    if (!(input instanceof Uint8Array) || !(input.buffer instanceof ArrayBuffer)) throw error('E_INVALID_ARGUMENT');
    // This also detects detached buffers, including detached zero-length views.
    ArrayBuffer.prototype.slice.call(input.buffer, 0, 0);
  } catch { throw error('E_INVALID_ARGUMENT'); }
  if (input.byteLength > max) throw error('E_LIMIT');
  return input;
}
function integer(value, min, max) {
  if (!Number.isSafeInteger(value) || value < min || value > max) throw error('E_INVALID_ARGUMENT');
  return value;
}
function handle(value) {
  if (typeof value !== 'bigint' || value <= 0n || value > 0x7fffffffffffffffn) throw error('E_INVALID_ARGUMENT');
  return value;
}
function handles(values) {
  if (!Array.isArray(values) || values.length < 1 || values.length > 16) throw error('E_INVALID_ARGUMENT');
  return values.map(handle);
}
function options(value) {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) throw error('E_INVALID_ARGUMENT');
  return value;
}
function context(value = EMPTY) { return bytes(value, limits.contextBytes); }
function cipherOptions(input = {}) {
  const value = options(input);
  const salt = bytes(value.salt, 32, true);
  if (salt && salt.length !== 32) throw error('E_INVALID_ARGUMENT');
  return [salt, bytes(value.pepper, limits.contextBytes, true), bytes(value.aadStatic, limits.contextBytes, true)];
}

/** Load once per realm. Supply moduleOrPath for bundlers or an offline cache. */
export function initGenCypherWasm(input = {}) {
  try { options(input); } catch (cause) { return Promise.reject(cause); }
  if (poisoned) return Promise.reject(error('E_WASM_FAILED'));
  const source = input.moduleOrPath ?? new URL('./gen_cypher_wasm_bg.wasm', import.meta.url);
  const identity = source instanceof URL ? source.href : source;
  if (initializing) {
    if (input.moduleOrPath !== undefined && identity !== selectedSource) return Promise.reject(error('E_INIT_CONFLICT'));
    return initializing;
  }
  selectedSource = identity;
  initializing = (async () => {
    if (globalThis.isSecureContext === false || typeof WebAssembly !== 'object'
        || typeof globalThis.crypto?.getRandomValues !== 'function') throw error('E_UNSUPPORTED_ENVIRONMENT');
    const probe = new Uint8Array(32);
    try { globalThis.crypto.getRandomValues(probe); } catch { throw error('E_RANDOM'); }
    finally { probe.fill(0); }
    await initialize({ module_or_path: source });
    if (abiVersion() !== VERSION || suiteId() !== SUITE_ID) {
      poisoned = true;
      throw error('E_ABI_MISMATCH');
    }
    ready = true;
    return Object.freeze({ version: VERSION, suiteId: SUITE_ID });
  })().catch(cause => {
    initializing = undefined;
    if (isTrap(cause)) {
      poisoned = true;
      throw error('E_WASM_FAILED');
    }
    throw cause;
  });
  return initializing;
}

export class GenCypherWasm {
  #raw;
  constructor(token, raw) {
    if (token !== INTERNAL) throw error('E_INVALID_ARGUMENT');
    this.#raw = raw;
  }
  static createCypher(masterKey, subkeys = [], input = {}) {
    live();
    const master = bytes(masterKey, 64);
    if (![32, 64].includes(master.length) || !Array.isArray(subkeys)) throw error('E_INVALID_ARGUMENT');
    if (subkeys.length > 64) throw error('E_LIMIT');
    const keys = subkeys.map(key => {
      bytes(key, 64);
      if (![32, 64].includes(key.length)) throw error('E_INVALID_ARGUMENT');
      return key;
    });
    const args = cipherOptions(input);
    return new GenCypherWasm(INTERNAL, invoke(() => new WasmCipher(master, keys, ...args)));
  }
  #use(operation) {
    if (!this.#raw) throw error('E_CLOSED');
    return invoke(() => operation(this.#raw));
  }
  get cipherWidth() { return this.#use(raw => raw.cipherWidth); }
  get subkeyCount() { return this.#use(raw => raw.subkeyCount); }
  encode(plaintext, aad) {
    return this.#use(raw => raw.encode(bytes(plaintext, limits.messageBytes), bytes(aad, limits.contextBytes, true)));
  }
  decode(envelope, aad) {
    return this.#use(raw => raw.decode(bytes(envelope, limits.messageBytes), bytes(aad, limits.contextBytes, true)));
  }
  encodeFile(plaintext, input = {}) {
    const value = options(input);
    return this.#use(raw => raw.encodeFile(bytes(plaintext, limits.filePlaintextBytes),
      bytes(value.aad, limits.fileAadBytes, true),
      integer(value.chunkSize ?? limits.defaultFileChunkBytes, 1, 2 * 1024 * 1024),
      integer(value.maxOutputBytes ?? limits.fileEnvelopeBytes, 1, limits.fileEnvelopeBytes)));
  }
  decodeFile(envelope, input = {}) {
    const value = options(input);
    return this.#use(raw => raw.decodeFile(bytes(envelope, limits.fileEnvelopeBytes),
      bytes(value.aad, limits.fileAadBytes, true),
      integer(value.maxOutputBytes ?? limits.filePlaintextBytes, 1, limits.filePlaintextBytes)));
  }
  destroy() {
    const raw = this.#raw;
    this.#raw = undefined;
    if (raw && !poisoned) { try { invoke(() => raw.destroy()); } finally { if (!poisoned) raw.free(); } }
  }
}

export class GenCypherVaultWasm {
  #raw;
  constructor() { this.#raw = invoke(() => new WasmVault()); }
  #use(operation) {
    if (!this.#raw) throw error('E_CLOSED');
    return invoke(() => operation(this.#raw));
  }
  generate(usage) { return this.#use(raw => raw.generate(integer(usage, 1, 9))); }
  destroyHandle(id) { return this.#use(raw => raw.destroyHandle(handle(id))); }
  importSecret(usage, value) { return this.#use(raw => raw.importSecret(integer(usage, 1, 9), bytes(value, 64))); }
  importRecoveryKey(value) { return this.#use(raw => raw.importRecoveryKey(bytes(value, 32))); }
  publicKey(id, usage) { return this.#use(raw => raw.publicKey(handle(id), integer(usage, 1, 2))); }
  encapsulate(publicKey) {
    const [ciphertext, secret] = this.#use(raw => raw.encapsulate(bytes(publicKey, 1184)));
    return { ciphertext, secret };
  }
  decapsulate(id, ciphertext) { return this.#use(raw => raw.decapsulate(handle(id), bytes(ciphertext, 1088))); }
  sign(id, message, ctx = EMPTY) { return this.#use(raw => raw.sign(handle(id), bytes(message, limits.messageBytes), bytes(ctx, 255))); }
  verify(publicKey, message, signature, ctx = EMPTY) {
    return this.#use(raw => raw.verify(bytes(publicKey, 1952), bytes(message, limits.messageBytes), bytes(ctx, 255), bytes(signature, 3309)));
  }
  hkdfSha3_512(ids, salt, info, usage) {
    return this.#use(raw => raw.hkdfSha3_512(handles(ids), context(salt), context(info), integer(usage, 1, 9)));
  }
  kmac256(ids, message, customization, usage) {
    return this.#use(raw => raw.kmac256(handles(ids), context(message), context(customization), integer(usage, 1, 9)));
  }
  blake3DeriveKey(ids, ctx, usage) {
    return this.#use(raw => raw.blake3DeriveKey(handles(ids), context(ctx), integer(usage, 1, 9)));
  }
  bindUsage(id, usage) { return this.#use(raw => raw.bindUsage(handle(id), integer(usage, 1, 9))); }
  openCipher(id, input = {}) {
    const raw = this.#use(vault => vault.openCipher(handle(id), ...cipherOptions(input)));
    return new GenCypherWasm(INTERNAL, raw);
  }
  seal(id, sealingKey, aad) { return this.#use(raw => raw.seal(handle(id), handle(sealingKey), context(aad))); }
  unseal(blob, sealingKey, usage, aad) {
    return this.#use(raw => raw.unseal(bytes(blob, 112), handle(sealingKey), integer(usage, 1, 9), context(aad)));
  }
  macTag(id, message, customization, length = 64) {
    return this.#use(raw => raw.macTag(handle(id), bytes(message, limits.messageBytes), context(customization), integer(length, 16, 128)));
  }
  verifyMac(id, message, customization, tag) {
    return this.#use(raw => raw.verifyMac(handle(id), bytes(message, limits.messageBytes), context(customization), bytes(tag, 128)));
  }
  destroy() {
    const raw = this.#raw;
    this.#raw = undefined;
    if (raw && !poisoned) { try { invoke(() => raw.destroy()); } finally { if (!poisoned) raw.free(); } }
  }
}
