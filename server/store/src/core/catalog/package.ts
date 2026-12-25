import { createHash } from "node:crypto";
export const PACKAGE_LIMIT = 2 * 1024 * 1024;
export const ENVELOPE_LIMIT = PACKAGE_LIMIT * 4;
const MAGIC = Buffer.from([71, 65, 80, 80, 0, 1, 0, 0]);
const MAGIC_V2 = Buffer.from([71, 65, 80, 80, 0, 2, 0, 0]);
const MAGIC_V3 = Buffer.from([71, 65, 80, 80, 0, 3, 0, 0]);
const CONTEXT = Buffer.from("ogen.package.v1");
export const hash = (data: Uint8Array): Buffer =>
  createHash("sha3-256").update(data).digest();
export interface Manifest {
  bundle: string;
  name: string;
  description: string;
  version: string;
  abi: 2 | 3 | 4 | 5 | 6;
  target?: {
    architecture: "aarch64" | "x86_64";
    surfaces: ("compact" | "windowed")[];
    viewport: {
      minWidth: number;
      minHeight: number;
      maxWidth: number;
      maxHeight: number;
    };
    requiredInputs: number;
  };
  permissions: number;
  dataSchema: number;
  iconColor: number;
  fields: { key: string; label: string; kind: number; ttl: number }[];
  integration?: {
    actions: {
      id: number;
      key: string;
      title: string;
      permissions: number;
      accountRequired: boolean;
      assistantAllowed: boolean;
      confirmation: "always" | "user";
      result: number | null;
      parameters: { key: string; kind: number; required: boolean }[];
    }[];
    // Catalogue metadata contains hashes, never SVG markup for a web renderer.
    icons?: { darkHash: string; lightHash: string };
    vectors?: { id: number; name: string; digest: string }[];
  };
}
export interface VerifiedRelease {
  id: string;
  publisher: string;
  artifact: string;
  manifest: Manifest;
  bytes: number;
  publicKey: string;
  manifestDigest?: string;
  programDigest?: string;
  project?: ProjectMetadata;
}
/** Derived by the canonical Rust validator from the signed typed program. */
export interface ProjectMetadata {
  schema: "ogen-project-metadata:1";
  project: string;
  revision: string;
  sourceDigest: string;
  programDigest: string;
}
type Verifier = (
  key: Uint8Array,
  message: Uint8Array,
  signature: Uint8Array,
  context: Uint8Array,
) => boolean;
class Cbor {
  private at = 0;
  constructor(private readonly bytes: Buffer) {}
  take(size: number): Buffer {
    if (
      !Number.isSafeInteger(size) ||
      size < 0 ||
      this.at + size > this.bytes.length
    )
      throw new Error("package_invalid");
    const value = this.bytes.subarray(this.at, this.at + size);
    this.at += size;
    return value;
  }
  head(major: number): bigint {
    const first = this.take(1)[0]!;
    if (first >> 5 !== major) throw new Error("package_invalid");
    const tag = first & 31;
    if (tag < 24) return BigInt(tag);
    const widths: Record<number, number> = { 24: 1, 25: 2, 26: 4, 27: 8 };
    const size = widths[tag];
    if (!size) throw new Error("package_invalid");
    const raw = this.take(size);
    let value = 0n;
    for (const b of raw) value = (value << 8n) | BigInt(b);
    if (value < 24n || (size > 1 && value < 1n << BigInt((size / 2) * 8)))
      throw new Error("package_noncanonical");
    return value;
  }
  integer(max: bigint = 0xffff_ffff_ffff_ffffn): bigint {
    const n = this.head(0);
    if (n > max) throw new Error("package_invalid");
    return n;
  }
  array(max: number): number {
    const n = this.head(4);
    if (n > BigInt(max)) throw new Error("package_invalid");
    return Number(n);
  }
  byteString(exact: number): Buffer {
    if (this.head(2) !== BigInt(exact)) throw new Error("package_invalid");
    return this.take(exact);
  }
  text(max: number): string {
    const n = this.head(3);
    if (n > BigInt(max)) throw new Error("package_invalid");
    const bytes = this.take(Number(n));
    const text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    if (/[\p{Cc}\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff]/u.test(text))
      throw new Error("package_invalid");
    return text;
  }
  boolean(): boolean {
    const tag = this.take(1)[0];
    if (tag !== 0xf4 && tag !== 0xf5) throw new Error("package_invalid");
    return tag === 0xf5;
  }
  null(): boolean {
    if (this.bytes[this.at] !== 0xf6) return false;
    this.at++;
    return true;
  }
  svgHash(): string {
    const n = this.head(3);
    if (n === 0n || n > 1536n) throw new Error("package_invalid");
    const bytes = this.take(Number(n));
    if (
      !bytes.every(
        (b) =>
          (b >= 32 && b <= 126 && b !== 38) || b === 9 || b === 10 || b === 13,
      )
    )
      throw new Error("package_invalid");
    const source = bytes.toString("ascii").trim();
    if (!source.startsWith("<svg ") || !source.endsWith("</svg>"))
      throw new Error("package_invalid");
    // The OS owns the inert vector-profile parser. The store authenticates the
    // bounded source as opaque package content and never renders/exports markup.
    return hash(bytes).toString("hex");
  }
  finish() {
    if (this.at !== this.bytes.length) throw new Error("package_invalid");
  }
}
export function parseManifest(bytes: Buffer): Manifest {
  if (bytes.length > 4096) throw new Error("package_invalid");
  const r = new Cbor(bytes);
  const entries = r.head(5);
  if (entries !== 10n && entries !== 11n && entries !== 12n)
    throw new Error("package_invalid");
  let key = 0n;
  const next = () => {
    if (r.integer() !== key++) throw new Error("package_noncanonical");
  };
  next();
  const bundle = r.text(64);
  next();
  const name = r.text(48);
  next();
  const description = r.text(96);
  next();
  const version = r.integer();
  next();
  const abi = r.integer();
  next();
  const permissions = Number(r.integer(0x3fffffn));
  next();
  const dataSchema = Number(r.integer(0xffff_ffffn));
  next();
  const iconColor = Number(r.integer(0xffff_ffffn));
  next();
  const count = r.array(8);
  const fields: Manifest["fields"] = [];
  for (let i = 0; i < count; i++) {
    if (r.array(4) !== 4) throw new Error("package_invalid");
    const key = r.text(24);
    const label = r.text(32);
    const kind = Number(r.integer(2n));
    const ttl = Number(r.integer(86400n));
    if (
      !key ||
      !label ||
      ttl === 0 ||
      fields.some((f) => f.key === key) ||
      !Array.from(key).every((c) => /[a-z0-9_]/.test(c))
    )
      throw new Error("package_invalid");
    fields.push({ key, label, kind, ttl });
  }
  next();
  const format = r.integer();
  if (
    (entries !== 10n || format !== 1n) &&
    (entries !== 11n || (format !== 2n && format !== 3n)) &&
    !((entries === 10n || entries === 11n) && format === 4n) &&
    !(entries === 12n && (format === 5n || format === 6n))
  )
    throw new Error("package_invalid");
  let integration: Manifest["integration"];
  if (
    format >= 4n !== abi >= 4n ||
    format >= 5n !== abi >= 5n ||
    (format === 6n) !== (abi === 6n)
  )
    throw new Error("package_invalid");
  if (entries >= 11n) {
    next();
    if (!(format >= 5n && r.null())) {
      if (r.array(4) !== (format >= 4n ? 3 : 2))
        throw new Error("package_invalid");
      const count = r.array(8);
      const actions: NonNullable<Manifest["integration"]>["actions"] = [];
      for (let i = 0; i < count; i++) {
        if (r.array(9) !== (format >= 3n ? 9 : 8))
          throw new Error("package_invalid");
        const id = Number(r.integer(65535n)),
          key = r.text(24),
          title = r.text(48),
          required = Number(r.integer(0x3fffffn));
        const accountRequired = r.boolean(),
          assistantAllowed = r.boolean();
        if (
          r.integer() !== (format >= 3n ? 2n : 1n) ||
          id === 0 ||
          !title ||
          !/^[a-z0-9_]+$/.test(key) ||
          actions.some((a) => a.id === id || a.key === key) ||
          (required & ~permissions) !== 0
        )
          throw new Error("package_invalid");
        const parameters: (typeof actions)[number]["parameters"] = [];
        const size = r.array(3);
        for (let p = 0; p < size; p++) {
          if (r.array(3) !== 3) throw new Error("package_invalid");
          const key = r.text(24),
            kind = Number(r.integer(2n)),
            required = r.boolean();
          if (
            !/^[a-z0-9_]+$/.test(key) ||
            parameters.some((p) => p.key === key)
          )
            throw new Error("package_invalid");
          parameters.push({ key, kind, required });
        }
        const result = format >= 3n ? Number(r.integer(3n)) : 0;
        actions.push({
          id,
          key,
          title,
          permissions: required,
          accountRequired,
          assistantAllowed,
          confirmation: format >= 3n ? "user" : "always",
          result: result === 0 ? null : result - 1,
          parameters,
        });
      }
      let icons: NonNullable<Manifest["integration"]>["icons"];
      if (!r.null()) {
        if (r.array(2) !== 2) throw new Error("package_invalid");
        icons = { darkHash: r.svgHash(), lightHash: r.svgHash() };
      }
      const vectors: NonNullable<Manifest["integration"]>["vectors"] = [];
      if (format >= 4n) {
        const count = r.array(32);
        for (let i = 0; i < count; i++) {
          if (r.array(3) !== 3) throw new Error("package_invalid");
          const id = Number(r.integer(4095n)),
            name = r.text(32),
            digest = r.byteString(32).toString("hex");
          if (
            !id ||
            !/^[a-z0-9_]+$/.test(name) ||
            vectors.some((v) => v.id >= id || v.name === name)
          )
            throw new Error("package_invalid");
          vectors.push({ id, name, digest });
        }
      }
      if (actions.length === 0 && !icons && vectors.length === 0)
        throw new Error("package_invalid");
      integration = {
        actions,
        ...(icons ? { icons } : {}),
        ...(vectors.length ? { vectors } : {}),
      };
    }
  }
  let target: Manifest["target"];
  if (format >= 5n) {
    next();
    if (r.array(8) !== 8 || r.integer() !== 1n)
      throw new Error("package_invalid");
    const machine = Number(r.integer(65535n));
    if (![62, 183].includes(machine)) throw new Error("package_invalid");
    const surfaces = Number(r.integer(3n));
    const minWidth = Number(r.integer(1600n)),
      minHeight = Number(r.integer(1200n)),
      maxWidth = Number(r.integer(1600n)),
      maxHeight = Number(r.integer(1200n)),
      requiredInputs = Number(r.integer(7n));
    if (
      !surfaces ||
      !minWidth ||
      !minHeight ||
      minWidth > maxWidth ||
      minHeight > maxHeight
    )
      throw new Error("package_invalid");
    target = {
      architecture: machine === 62 ? "x86_64" : "aarch64",
      surfaces: [
        ...(surfaces & 1 ? ["compact" as const] : []),
        ...(surfaces & 2 ? ["windowed" as const] : []),
      ],
      viewport: { minWidth, minHeight, maxWidth, maxHeight },
      requiredInputs,
    };
  }
  r.finish();
  if (fields.length > 0 && (permissions & (1 << 13)) === 0)
    throw new Error("package_invalid");
  if (
    !/^[a-z0-9-]+(?:\.[a-z0-9-]+)+$/.test(bundle) ||
    bundle.startsWith("os.") ||
    !name ||
    version === 0n ||
    dataSchema === 0 ||
    (abi !== 2n && abi !== 3n && abi !== 4n && abi !== 5n && abi !== 6n)
  )
    throw new Error("package_invalid");
  return {
    bundle,
    name,
    description,
    version: version.toString(),
    abi: Number(abi) as Manifest["abi"],
    ...(target ? { target } : {}),
    permissions,
    dataSchema,
    iconColor,
    fields,
    ...(integration ? { integration } : {}),
  };
}
export function verifyPackage(
  input: Uint8Array,
  verify: Verifier,
): VerifiedRelease {
  const bytes = Buffer.from(input.buffer, input.byteOffset, input.byteLength);
  if (
    bytes.length < 16 ||
    bytes.length > PACKAGE_LIMIT ||
    (!bytes.subarray(0, 8).equals(MAGIC) &&
      !bytes.subarray(0, 8).equals(MAGIC_V2) &&
      !bytes.subarray(0, 8).equals(MAGIC_V3))
  )
    throw new Error("package_invalid");
  const v3 = bytes.subarray(0, 8).equals(MAGIC_V3),
    resourcesPresent = v3 || bytes.subarray(0, 8).equals(MAGIC_V2),
    header = v3 ? 24 : resourcesPresent ? 20 : 16;
  if (bytes.length < header) throw new Error("package_invalid");
  const resourceLength = resourcesPresent ? bytes.readUInt32LE(16) : 0,
    programLength = v3 ? bytes.readUInt32LE(20) : 0;
  const manifestLength = bytes.readUInt32LE(8),
    elfLength = bytes.readUInt32LE(12);
  const keyStart = header + manifestLength;
  if (
    manifestLength === 0 ||
    manifestLength > 4096 ||
    elfLength === 0 ||
    resourceLength > 1024 * 1024 ||
    programLength > 1024 * 1024 ||
    (v3 && programLength === 0) ||
    keyStart + 1952 + 3309 + elfLength + resourceLength + programLength !==
      bytes.length
  )
    throw new Error("package_invalid");
  const encoded = bytes.subarray(header, keyStart),
    publicKey = bytes.subarray(keyStart, keyStart + 1952),
    signature = bytes.subarray(keyStart + 1952, keyStart + 5261),
    elf = bytes.subarray(keyStart + 5261, keyStart + 5261 + elfLength),
    resources = bytes.subarray(
      keyStart + 5261 + elfLength,
      bytes.length - programLength,
    ),
    program = bytes.subarray(bytes.length - programLength);
  const manifest = parseManifest(encoded);
  if (resourcesPresent !== manifest.abi >= 4 || v3 !== (manifest.abi === 6))
    throw new Error("package_invalid");
  // Resource parsing and semantic validation are performed by the canonical Rust validator.
  const message = Buffer.concat([
    bytes.subarray(0, header),
    encoded,
    hash(elf),
    ...(resourcesPresent ? [hash(resources)] : []),
    ...(v3 ? [hash(program)] : []),
  ]);
  if (!verify(publicKey, message, signature, CONTEXT))
    throw new Error("package_signature_invalid");
  validateElf(elf, manifest.target?.architecture ?? "aarch64");
  const publisher = hash(publicKey),
    length = Buffer.alloc(8);
  length.writeBigUInt64LE(BigInt(Buffer.byteLength(manifest.bundle)));
  const id = hash(
    Buffer.concat([
      Buffer.from("ogen.application.v1\0"),
      publisher,
      length,
      Buffer.from(manifest.bundle),
    ]),
  ).toString("hex");
  if (/^0{62}/.test(id)) throw new Error("package_invalid");
  return {
    id,
    publisher: publisher.toString("hex"),
    artifact: hash(bytes).toString("hex"),
    manifest,
    bytes: bytes.length,
    publicKey: publicKey.toString("base64"),
    manifestDigest: hash(encoded).toString("hex"),
    ...(v3 ? { programDigest: hash(program).toString("hex") } : {}),
  };
}
function validateElf(elf: Buffer, architecture: "aarch64" | "x86_64"): void {
  if (
    elf.length < 64 ||
    elf.length > 1024 * 1024 ||
    !elf.subarray(0, 7).equals(Buffer.from([127, 69, 76, 70, 2, 1, 1])) ||
    elf.readUInt16LE(16) !== 2 ||
    elf.readUInt16LE(18) !== (architecture === "aarch64" ? 183 : 62) ||
    elf.readUInt32LE(20) !== 1 ||
    elf.readUInt16LE(52) !== 64 ||
    elf.readUInt16LE(54) !== 56
  )
    throw new Error("elf_invalid");
  const number = (at: number) => {
    const n = elf.readBigUInt64LE(at);
    if (n > BigInt(Number.MAX_SAFE_INTEGER)) throw new Error("elf_invalid");
    return Number(n);
  };
  const start = number(32),
    count = elf.readUInt16LE(56),
    entry = number(24);
  if (
    count < 1 ||
    count > 8 ||
    start < 64 ||
    start + count * 56 > elf.length ||
    (architecture === "aarch64" && entry % 4 !== 0)
  )
    throw new Error("elf_invalid");
  const pages = new Set<number>();
  let executable = false;
  for (let i = 0; i < count; i++) {
    const p = start + i * 56,
      flags = elf.readUInt32LE(p + 4),
      offset = number(p + 8),
      address = number(p + 16),
      fileSize = number(p + 32),
      memorySize = number(p + 40);
    if (
      elf.readUInt32LE(p) !== 1 ||
      ![4, 5, 6].includes(flags) ||
      number(p + 24) !== address ||
      number(p + 48) !== 4096 ||
      memorySize === 0 ||
      fileSize > memorySize ||
      address < 0x50000000 ||
      address + memorySize > 0x50010000 ||
      offset % 4096 !== 0 ||
      address % 4096 !== 0 ||
      offset + fileSize > elf.length
    )
      throw new Error("elf_invalid");
    for (let page = address; page < address + memorySize; page += 4096) {
      if (pages.has(page)) throw new Error("elf_invalid");
      pages.add(page);
    }
    if (flags === 5 && entry >= address && entry < address + fileSize)
      executable = true;
  }
  if (!executable) throw new Error("elf_invalid");
}
