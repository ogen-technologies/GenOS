/** Only the initializer is asynchronous. Run all cryptographic operations in your worker. */
export const VERSION: 3;
export const SUITE_ID: 773;
export const limits: Readonly<{
  messageBytes: number; contextBytes: number; filePlaintextBytes: number;
  fileEnvelopeBytes: number; fileAadBytes: number; defaultFileChunkBytes: number;
}>;
export type WasmSource = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;
export function initGenCypherWasm(options?: { moduleOrPath?: WasmSource | Promise<WasmSource> }): Promise<Readonly<{ version: 3; suiteId: 773 }>>;
export interface CipherOptions { salt?: Uint8Array; pepper?: Uint8Array; aadStatic?: Uint8Array; }
export interface FileEncodeOptions { aad?: Uint8Array; chunkSize?: number; maxOutputBytes?: number; }
export interface FileDecodeOptions { aad?: Uint8Array; maxOutputBytes?: number; }
export type GenCypherWasmErrorCode = 'E_NOT_INITIALIZED' | 'E_INIT_CONFLICT' | 'E_UNSUPPORTED_ENVIRONMENT'
  | 'E_RANDOM' | 'E_ABI_MISMATCH' | 'E_WASM_FAILED' | 'E_CLOSED' | 'E_INVALID_ARGUMENT'
  | 'E_INVALID_KEY' | 'E_HANDLE_CLOSED' | 'E_HANDLE_USAGE' | 'E_LIMIT' | 'E_AUTHENTICATION'
  | 'E_INTERNAL' | 'E_CRYPTO' | 'E_IO';
export interface GenCypherWasmError extends Error { name: 'GenCypherError'; code: GenCypherWasmErrorCode; }

/** Owns a Rust session. Inputs are copied; destroy explicitly in a finally block. */
export class GenCypherWasm {
  private constructor();
  static createCypher(masterKey: Uint8Array, subkeys?: readonly Uint8Array[], options?: CipherOptions): GenCypherWasm;
  readonly cipherWidth: number;
  readonly subkeyCount: number;
  encode(plaintext: Uint8Array, aad?: Uint8Array): Uint8Array;
  decode(envelope: Uint8Array, aad?: Uint8Array): Uint8Array;
  encodeFile(plaintext: Uint8Array, options?: FileEncodeOptions): Uint8Array;
  decodeFile(envelope: Uint8Array, options?: FileDecodeOptions): Uint8Array;
  /** Idempotent. A session remains independent from the vault that opened it. */
  destroy(): void;
}
/** Opaque identifiers scoped to one vault and one WASM realm; never persist them. */
export type MaterialHandle = bigint;
export const MaterialUsage: Readonly<{
  MlKem768Private: 1; MlDsa65Private: 2; SharedSecret: 3; KdfSecret: 4;
  XgenK512: 5; SealingKey: 6; KdfSecret32: 7; MacKey: 8; SasKey: 9;
}>;
export type MaterialUsageId = typeof MaterialUsage[keyof typeof MaterialUsage];
export type DerivedUsage = 4 | 5 | 6 | 7 | 8 | 9;
/** No raw private-key, shared-secret or derived-secret export is provided. */
export class GenCypherVaultWasm {
  constructor();
  generate(usage: Exclude<MaterialUsageId, 3>): MaterialHandle;
  destroyHandle(handle: MaterialHandle): void;
  /** Copies inputs; unlike the Rust slice API, the JavaScript array is preserved. */
  importSecret(usage: 3 | 4 | 7, bytes: Uint8Array): MaterialHandle;
  importRecoveryKey(bytes: Uint8Array): MaterialHandle;
  publicKey(handle: MaterialHandle, usage: 1 | 2): Uint8Array;
  encapsulate(publicKey: Uint8Array): { ciphertext: Uint8Array; secret: MaterialHandle };
  decapsulate(privateKey: MaterialHandle, ciphertext: Uint8Array): MaterialHandle;
  sign(privateKey: MaterialHandle, message: Uint8Array, context?: Uint8Array): Uint8Array;
  verify(publicKey: Uint8Array, message: Uint8Array, signature: Uint8Array, context?: Uint8Array): boolean;
  hkdfSha3_512(inputs: readonly MaterialHandle[], salt: Uint8Array, info: Uint8Array, usage: DerivedUsage): MaterialHandle;
  kmac256(inputs: readonly MaterialHandle[], message: Uint8Array, customization: Uint8Array, usage: DerivedUsage): MaterialHandle;
  /** Context is nonempty UTF-8 encoded bytes. No implicit label is added. */
  blake3DeriveKey(inputs: readonly MaterialHandle[], context: Uint8Array, usage: DerivedUsage): MaterialHandle;
  bindUsage(handle: MaterialHandle, usage: 5 | 6 | 8 | 9): MaterialHandle;
  /** Existing Rust vault contract: XgenK512 master, no additional subkeys. */
  openCipher(handle: MaterialHandle, options?: CipherOptions): GenCypherWasm;
  seal(handle: MaterialHandle, sealingKey: MaterialHandle, aad: Uint8Array): Uint8Array;
  unseal(blob: Uint8Array, sealingKey: MaterialHandle, usage: MaterialUsageId, aad: Uint8Array): MaterialHandle;
  macTag(handle: MaterialHandle, message: Uint8Array, customization: Uint8Array, length?: number): Uint8Array;
  verifyMac(handle: MaterialHandle, message: Uint8Array, customization: Uint8Array, tag: Uint8Array): boolean;
  destroy(): void;
}
