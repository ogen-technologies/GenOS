/** Exact binary v2 consumed by Rust. This parser verifies public framing only;
 * ML-DSA verifies the whole manifest, while the server never decrypts GCSL. */
import { base64, digest, integer, label } from "../../services/validation";
import { CloudError } from "../../services/errors";
class Reader {
  offset = 0;
  constructor(readonly bytes: Buffer) {}
  take(n: number): Buffer {
    if (
      !Number.isSafeInteger(n) ||
      n < 0 ||
      this.offset + n > this.bytes.length
    )
      throw new CloudError("cloud_portable_truncated");
    const bytes = this.bytes.subarray(this.offset, this.offset + n);
    this.offset += n;
    return bytes;
  }
  number() {
    return this.take(4).readUInt32BE();
  }
  hex() {
    return this.take(32).toString("hex");
  }
}
export type PortableRecipient = {
  deviceId: string;
  keyVersion: number;
  publicDigest: string;
};
export type Portable = ReturnType<typeof portable>;
export function portable(encoded: string) {
  const bytes = base64(encoded, 6000, 32768),
    r = new Reader(bytes);
  if (
    !r.take(8).equals(Buffer.from("OGPE\x02\0\0\0")) ||
    !r.take(8).equals(Buffer.from("OGPM\x02\0\0\0")) ||
    r.take(2).readUInt16BE() !== 0x0309
  )
    throw new CloudError("cloud_portable_profile");
  const algorithmId = r.take(1)[0]!;
  const algorithm = (
    { 1: "ML-KEM-768", 2: "ML-DSA-65", 3: "XGEN-K512" } as Record<
      number,
      string
    >
  )[algorithmId];
  if (!algorithm || r.take(1)[0] !== 0)
    throw new CloudError("cloud_portable_algorithm");
  const accountId = r.hex(),
    keyId = r.hex(),
    materialVersion = integer(r.number(), 1, 256),
    fingerprint = r.hex();
  if ([accountId, keyId, fingerprint].includes("0".repeat(64)))
    throw new CloudError("cloud_portable_identity");
  const envelopeRevision = integer(r.number(), 1, 256),
    policy = r.take(1)[0]!;
  if (policy & ~15 || !r.take(3).equals(Buffer.alloc(3)))
    throw new CloudError("cloud_portable_policy");
  const previousManifest = r.hex(),
    length = r.number();
  if (length !== (algorithmId === 2 ? 80 : 112))
    throw new CloudError("cloud_portable_material");
  const material = r.take(length);
  if (
    !material.subarray(0, 4).equals(Buffer.from("GCSL")) ||
    material[6] !==
      ({ 1: 1, 2: 2, 3: 5 } as Record<number, number>)[algorithmId]
  )
    throw new CloudError("cloud_portable_material");
  const count = integer(r.take(1)[0], 1, 16),
    recipients: PortableRecipient[] = [];
  for (let n = 0; n < count; n++) {
    const deviceId = r.hex(),
      keyVersion = integer(r.number(), 1, 0xffffffff),
      publicDigest = r.hex();
    r.take(1088);
    const wrapped = r.take(80);
    if (
      deviceId === "0".repeat(64) ||
      publicDigest === "0".repeat(64) ||
      recipients.some((x) => x.deviceId === deviceId) ||
      wrapped.subarray(0, 4).toString() !== "GCSL" ||
      wrapped[6] !== 6
    )
      throw new CloudError("cloud_portable_recipient");
    recipients.push({ deviceId, keyVersion, publicDigest });
  }
  const signer = r.take(1952),
    unsigned = bytes.subarray(0, r.offset),
    signature = r.take(3309);
  if (r.offset !== bytes.length)
    throw new CloudError("cloud_portable_trailing");
  return {
    accountId,
    keyId,
    algorithm,
    materialVersion,
    envelopeRevision,
    fingerprint,
    policy,
    previousManifest,
    materialDigest: digest(material),
    recipients,
    signer,
    unsigned,
    signature,
    envelopeDigest: digest(bytes),
    encoded,
  };
}
export type PortableInput = {
  envelope: string;
  label: string;
  notBefore: number;
  expiresAt: number;
  receivingPublic?: string;
};
export function portableInput(value: PortableInput) {
  const parsed = portable(value.envelope),
    notBefore = integer(value.notBefore),
    expiresAt = integer(value.expiresAt);
  if (expiresAt !== 0 && expiresAt <= notBefore)
    throw new CloudError("cloud_key_validity_invalid");
  if (value.receivingPublic !== undefined)
    base64(value.receivingPublic, 1184, 1184);
  return {
    ...parsed,
    label: label(value.label),
    notBefore,
    expiresAt,
    receivingPublic: value.receivingPublic,
  };
}
