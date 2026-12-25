import type * as Cypher from "@ogen-technologies/gen-cypher/wasm" with {
  "resolution-mode": "import",
};
import { createHash, randomBytes } from "node:crypto";
import { digest } from "../../src/services/validation";
export type CryptoFixture = {
  vault: Cypher.GenCypherVaultWasm;
  crypto: typeof Cypher;
  material: bigint;
  publicKey: string;
};
const h = (v: number) => v.toString(16).padStart(64, "0");
type RecipientFixture = { id: string; publicKey: string; version?: number };
export const b32 = (v: number) => {
  const out = Buffer.alloc(4);
  out.writeUInt32BE(v);
  return out;
};
export function portableFixture(
  f: CryptoFixture,
  account: string,
  keyId: string,
  recipients: RecipientFixture[],
  options: {
    original?: ReturnType<typeof portableFixture>;
    signer?: bigint;
    policy?: number;
    material?: bigint;
    algorithm?: number;
    fingerprint?: string;
    dek?: bigint;
  } = {},
): {
  encoded: string;
  bytes: Buffer;
  descriptor: Buffer;
  material: Buffer;
  dek: bigint;
  fingerprint: string;
  revision: number;
  policy: number;
  recipients: RecipientFixture[];
} {
  const algorithm = options.algorithm ?? 2,
    materialHandle =
      options.material ??
      f.vault.generate(f.crypto.MaterialUsage.MlDsa65Private),
    fingerprint =
      options.fingerprint ??
      digest(
        f.vault.publicKey(
          materialHandle,
          f.crypto.MaterialUsage.MlDsa65Private,
        ),
      );
  const descriptor =
    options.original?.descriptor ??
    Buffer.concat([
      Buffer.from("OGPM\x02\0\0\0"),
      Buffer.from([3, 9, algorithm, 0]),
      Buffer.from(account, "hex"),
      Buffer.from(keyId, "hex"),
      b32(1),
      Buffer.from(fingerprint, "hex"),
    ]);
  const dek =
      options.dek ??
      options.original?.dek ??
      f.vault.generate(f.crypto.MaterialUsage.SealingKey),
    material =
      options.original?.material ??
      Buffer.from(f.vault.seal(materialHandle, dek, descriptor)),
    revision = (options.original?.revision ?? 0) + 1,
    policy = options.policy ?? 1;
  const wraps = recipients.map((r) => {
    const publicKey = Buffer.from(r.publicKey, "base64"),
      publicDigest = Buffer.from(digest(publicKey), "hex"),
      aad = Buffer.concat([
        Buffer.from("ogen.cloud.portfolio.wrap.v2"),
        descriptor,
        b32(revision),
        Buffer.from([policy]),
        Buffer.from(digest(material), "hex"),
        Buffer.from(r.id, "hex"),
        b32(r.version ?? 1),
        publicDigest,
      ]),
      kem = f.vault.encapsulate(publicKey),
      wrapping = f.vault.hkdfSha3_512(
        [kem.secret],
        Buffer.from(account, "hex"),
        aad,
        f.crypto.MaterialUsage.SealingKey,
      );
    return Buffer.concat([
      Buffer.from(r.id, "hex"),
      b32(r.version ?? 1),
      publicDigest,
      Buffer.from(kem.ciphertext),
      Buffer.from(f.vault.seal(dek, wrapping, aad)),
    ]);
  });
  const signer = options.signer ?? f.material,
    publicSigner = Buffer.from(
      f.vault.publicKey(signer, f.crypto.MaterialUsage.MlDsa65Private),
    ),
    unsigned = Buffer.concat([
      Buffer.from("OGPE\x02\0\0\0"),
      descriptor,
      b32(revision),
      Buffer.from([policy, 0, 0, 0]),
      Buffer.from(
        options.original ? digest(options.original.bytes) : "0".repeat(64),
        "hex",
      ),
      b32(material.length),
      material,
      Buffer.from([recipients.length]),
      ...wraps,
      publicSigner,
    ]);
  const bytes = Buffer.concat([
    unsigned,
    Buffer.from(
      f.vault.sign(
        signer,
        unsigned,
        Buffer.from("ogen.cloud.portfolio.manifest.v2"),
      ),
    ),
  ]);
  return {
    encoded: bytes.toString("base64"),
    bytes,
    descriptor,
    material,
    dek,
    fingerprint: options.original?.fingerprint ?? fingerprint,
    revision,
    policy,
    recipients,
  };
}
export function recoveryFixture(f: CryptoFixture, account: string) {
  const authentication = f.vault.generate(
      f.crypto.MaterialUsage.MlDsa65Private,
    ),
    receiving = f.vault.generate(f.crypto.MaterialUsage.MlKem768Private),
    authenticationPublic = Buffer.from(
      f.vault.publicKey(authentication, f.crypto.MaterialUsage.MlDsa65Private),
    ),
    receivingPublic = Buffer.from(
      f.vault.publicKey(receiving, f.crypto.MaterialUsage.MlKem768Private),
    ),
    origin = Buffer.from("https://cloud.ogen.test"),
    accountBytes = Buffer.from(account, "hex");
  const aad = Buffer.concat([
    Buffer.from("ogen.cloud.recovery.capsules.v2"),
    accountBytes,
    b32(1),
    Buffer.from(digest(origin), "hex"),
    Buffer.from(digest(authenticationPublic), "hex"),
    Buffer.from(digest(receivingPublic), "hex"),
  ]);
  const secret = randomBytes(32),
    source = f.vault.importSecret(f.crypto.MaterialUsage.KdfSecret32, secret),
    wrap = f.vault.hkdfSha3_512(
      [source],
      accountBytes,
      aad,
      f.crypto.MaterialUsage.SealingKey,
    );
  secret.fill(0);
  const canarySecret = randomBytes(64),
    canarySource = f.vault.importSecret(
      f.crypto.MaterialUsage.KdfSecret,
      canarySecret,
    ),
    canaryMaterial = f.vault.bindUsage(
      canarySource,
      f.crypto.MaterialUsage.XgenK512,
    ),
    canaryFingerprint = createHash("sha3-512")
      .update("quiet:conversation-key-fingerprint:sha3-512:v1")
      .update(canarySecret)
      .digest()
      .subarray(0, 32)
      .toString("hex");
  canarySecret.fill(0);
  const canary = portableFixture(
    f,
    account,
    h(401),
    [
      {
        id: digest(receivingPublic),
        publicKey: receivingPublic.toString("base64"),
      },
    ],
    {
      material: canaryMaterial,
      algorithm: 3,
      fingerprint: canaryFingerprint,
      policy: 7,
    },
  );
  const n = Buffer.alloc(2);
  n.writeUInt16BE(origin.length);
  const unsigned = Buffer.concat([
    Buffer.from("OGRK\x02\0\0\0"),
    Buffer.from([3, 9]),
    n,
    origin,
    accountBytes,
    b32(1),
    Buffer.alloc(48),
    Buffer.from(f.publicKey, "base64"),
    authenticationPublic,
    receivingPublic,
    Buffer.from(f.vault.seal(authentication, wrap, aad)),
    Buffer.from(f.vault.seal(receiving, wrap, aad)),
    b32(canary.bytes.length),
    canary.bytes,
  ]);
  const bytes = Buffer.concat([
      unsigned,
      Buffer.from(
        f.vault.sign(
          f.material,
          unsigned,
          Buffer.from("ogen.cloud.recovery.kit.v2"),
        ),
      ),
    ]),
    kitDigest = digest(bytes),
    message = Buffer.concat([
      Buffer.from(
        "OGEN-CLOUD-RECOVERY-2\nhttps://cloud.ogen.test\nverify-kit\n",
      ),
      accountBytes,
      b32(1),
      Buffer.from(kitDigest, "hex"),
      randomBytes(32),
    ]),
    signature = Buffer.from(
      f.vault.sign(
        authentication,
        message,
        Buffer.from("ogen.cloud.recovery.proof.v2"),
      ),
    );
  return {
    authentication,
    receiving,
    receivingPublic,
    kit: bytes.toString("base64"),
    kitDigest,
    message: message.toString("base64"),
    signature: signature.toString("base64"),
  };
}
