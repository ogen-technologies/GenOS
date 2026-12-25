import { engine } from "./support/engine";
import test from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { IdentityService } from "../src/core/identity/identity.service";
import { IdentityEntity } from "../src/core/identity/identity.entity";
import { WalletService } from "../src/core/wallet/wallet.service";
import { WasmVerifier } from "../src/services/crypto/verifier";
import { authority, type Authority } from "../src/services/authority";
import { digest, stable } from "../src/services/validation";
import { portableFixture, recoveryFixture, b32 } from "./support/portable";
import { SqliteFixture } from "./support/repository";
const h = (value: number) => value.toString(16).padStart(64, "0");
async function fixture() {
  const dir = await mkdtemp(path.join(tmpdir(), "ogen-cloud-domain-"));
  const repository = new SqliteFixture(path.join(dir, "cloud.sqlite"));
  const verifier = new WasmVerifier();
  let now = 1794760000;
  const identity = new IdentityService(
    repository,
    verifier,
    async () => false,
    "https://cloud.ogen.test",
    () => now,
    "device-key",
  );
  const wallet = new WalletService(repository, () => now, verifier);
  const crypto = await engine();
  const vault = new crypto.GenCypherVaultWasm();
  const material = vault.generate(crypto.MaterialUsage.MlDsa65Private);
  const publicKey = Buffer.from(
    vault.publicKey(material, crypto.MaterialUsage.MlDsa65Private),
  ).toString("base64");
  const deviceId = digest(Buffer.from(publicKey, "base64"));
  async function register(name = "user", operationId = h(1)) {
    const c = await identity.challenge(
      {
        purpose: "register",
        address: `${name}@ogen-technologies.com`,
        deviceId,
        operationId,
        publicKey,
      },
      "test-ip",
    );
    const signature = Buffer.from(
      vault.sign(
        material,
        Buffer.from(c.message, "base64"),
        Buffer.from("ogen.cloud.authentication.v1"),
      ),
    ).toString("base64");
    const session = await identity.complete(c.challengeId, signature);
    return {
      session,
      proof: await identity.authenticate(session.sessionToken),
      c,
      signature,
    };
  }
  async function enroll(
    proof: Authority,
    privateKey: bigint,
    key: string,
    name: string,
  ) {
    const receiving = vault.generate(crypto.MaterialUsage.MlKem768Private),
      receivingPublic = Buffer.from(
        vault.publicKey(receiving, crypto.MaterialUsage.MlKem768Private),
      ).toString("base64"),
      deviceId = digest(Buffer.from(key, "base64"));
    const c = await identity.enrollmentChallenge(proof, h(999), {
      deviceId,
      publicKey: key,
      receivingPublic,
      label: name,
    });
    const message = Buffer.from(c.message, "base64"),
      context = Buffer.from("ogen.cloud.device.approval.v2");
    await identity.enrollmentComplete(
      proof,
      c.challengeId,
      Buffer.from(vault.sign(privateKey, message, context)).toString("base64"),
      Buffer.from(vault.sign(material, message, context)).toString("base64"),
    );
    return { receiving, receivingPublic, deviceId };
  }
  return {
    dir,
    repository,
    verifier,
    identity,
    wallet,
    crypto,
    vault,
    material,
    publicKey,
    deviceId,
    register,
    enroll,
    setTime: (value: number) => {
      now = value;
    },
    close: async () => {
      vault.destroy();
      await verifier.close();
      repository.close();
      await rm(dir, { recursive: true, force: true });
    },
  };
}
function keyInput(
  f: Awaited<ReturnType<typeof fixture>>,
  keyId = h(77),
  version = 1,
) {
  const material = f.vault.generate(f.crypto.MaterialUsage.MlDsa65Private);
  const recovery = f.vault.importRecoveryKey(new Uint8Array(32).fill(7));
  try {
    return {
      keyId,
      label: "Clé signature",
      algorithm: "ML-DSA-65" as const,
      purposes: ["sign"],
      fingerprint: digest(
        f.vault.publicKey(material, f.crypto.MaterialUsage.MlDsa65Private),
      ),
      origin: "generated" as const,
      sealed: Buffer.from(
        f.vault.seal(material, recovery, Buffer.from("fixture")),
      ).toString("base64"),
      recipients: [
        {
          deviceId: f.deviceId,
          wrappedKey: Buffer.alloc(32, version).toString("base64"),
        },
      ],
      notBefore: 0,
      expiresAt: 0,
      exportable: true,
    };
  } finally {
    f.vault.destroyHandle(material);
    f.vault.destroyHandle(recovery);
  }
}
test("real ML-DSA challenge binds origin/address/device/operation, is consumed once and stores no bearer secret", async () => {
  const f = await fixture();
  try {
    const { session, proof, c, signature } = await f.register();
    assert.match(session.accountId, /^[a-f0-9]{64}$/);
    assert.deepEqual(
      (await f.identity.devices(proof)).map((v) => v.identityStrength),
      ["device-key"],
    );
    await assert.rejects(f.identity.complete(c.challengeId, signature));
    const rows = await f.repository.run((tx) =>
      tx.page("session", session.accountId, "", 10),
    );
    assert.equal(rows.length, 1);
    assert(!JSON.stringify(rows).includes(session.sessionToken));
    await assert.rejects(f.identity.authenticate(h(999)));
    const c2 = await f.identity.challenge(
      {
        purpose: "login",
        address: "user@ogen-technologies.com",
        deviceId: f.deviceId,
        operationId: h(2),
        publicKey: f.publicKey,
      },
      "test-ip",
    );
    const bad = f.vault.sign(
      f.material,
      Buffer.from(c2.message, "base64"),
      Buffer.from("wrong-context"),
    );
    await assert.rejects(
      f.identity.complete(c2.challengeId, Buffer.from(bad).toString("base64")),
    );
    const signature2 = f.vault.sign(
      f.material,
      Buffer.from(c2.message, "base64"),
      Buffer.from("ogen.cloud.authentication.v1"),
    );
    await f.identity.complete(
      c2.challengeId,
      Buffer.from(signature2).toString("base64"),
    );
    await f.identity.logout(proof);
    await assert.rejects(f.identity.authenticate(session.sessionToken));
  } finally {
    await f.close();
  }
});
test("registration is one-per-public-key, hardware-only never accepts self asserted evidence, expiry and rate limits apply", async () => {
  const f = await fixture();
  try {
    await f.register();
    await assert.rejects(f.register("other", h(2)));
    const strict = new IdentityService(
      f.repository,
      f.verifier,
      async () => false,
      "https://cloud.ogen.test",
      () => 1794760000,
      "hardware-only",
    );
    const c = await strict.challenge(
      {
        purpose: "register",
        address: "third@ogen-technologies.com",
        deviceId: h(44),
        publicKey: f.publicKey,
        operationId: h(44),
      },
      "strict-ip",
    );
    const signature = f.vault.sign(
      f.material,
      Buffer.from(c.message, "base64"),
      Buffer.from("ogen.cloud.authentication.v1"),
    );
    await assert.rejects(
      strict.complete(c.challengeId, Buffer.from(signature).toString("base64")),
    );
    const pending = await f.identity.challenge(
      {
        purpose: "login",
        address: "user@ogen-technologies.com",
        deviceId: f.deviceId,
        publicKey: f.publicKey,
        operationId: h(88),
      },
      "expiry-ip",
    );
    f.setTime(pending.expiresAt);
    await assert.rejects(
      f.identity.complete(
        pending.challengeId,
        Buffer.alloc(3309).toString("base64"),
      ),
    );
    for (let i = 0; i < 6; i++)
      await f.identity.challenge(
        {
          purpose: "login",
          address: "rate@ogen-technologies.com",
          deviceId: f.deviceId,
          publicKey: f.publicKey,
          operationId: h(100 + i),
        },
        "rate-ip",
      );
    await assert.rejects(
      f.identity.challenge(
        {
          purpose: "login",
          address: "rate@ogen-technologies.com",
          deviceId: f.deviceId,
          publicKey: f.publicKey,
          operationId: h(500),
        },
        "rate-ip",
      ),
    );
  } finally {
    await f.close();
  }
});
test("wallet metadata, rotation, audit and receipts commit atomically and survive reopen; revoked envelope cannot replay", async () => {
  const f = await fixture();
  try {
    const { proof, session } = await f.register();
    const input = keyInput(f);
    const created = await f.wallet.put(proof, h(10), 0, input);
    assert.equal(created.revision, 1);
    assert.deepEqual(await f.wallet.put(proof, h(10), 0, input), created);
    await assert.rejects(
      f.wallet.put(proof, h(10), 0, { ...input, label: "changed" }),
    );
    const list = await f.wallet.list(proof);
    assert.equal(list.items.length, 1);
    assert(!JSON.stringify(list).includes(input.sealed));
    const exported = await f.wallet.exportEnvelope(
      proof,
      h(11),
      1,
      input.keyId,
      1,
    );
    assert.equal(exported.sealed, input.sealed);
    const receipts = await f.repository.run((tx) =>
      tx.page("receipt", session.accountId, "", 32),
    );
    assert(!JSON.stringify(receipts).includes(input.sealed));
    const next = keyInput(f, input.keyId, 2);
    await f.wallet.rotate(proof, h(12), 2, next);
    const audit = await f.wallet.audit(proof);
    assert.equal(audit.items.length, 3);
    let previous = "0".repeat(64);
    for (const event of audit.items) {
      assert.equal(event.previousHash, previous);
      const { hash, ...body } = event;
      assert.equal(hash, digest(stable(body)));
      previous = String(hash);
    }
    const reopened = new SqliteFixture(path.join(f.dir, "cloud.sqlite"));
    try {
      const restored = await new WalletService(reopened, () => 1794760000).list(
        proof,
      );
      assert.equal(restored.revision, 3);
    } finally {
      reopened.close();
    }
    await f.wallet.revoke(proof, h(13), 3, input.keyId, "Remplacée");
    await assert.rejects(
      f.wallet.exportEnvelope(proof, h(11), 1, input.keyId, 1),
    );
    await assert.rejects(
      f.wallet.rotate(proof, h(14), 4, keyInput(f, input.keyId, 3)),
    );
  } finally {
    await f.close();
  }
});
test("wallet refuses forged authority, cross-account recipients, stale revisions and transaction failure leaves no audit or key", async () => {
  const f = await fixture();
  try {
    const { proof, session } = await f.register();
    const input = keyInput(f);
    await assert.rejects(f.wallet.put({} as Authority, h(10), 0, input));
    await assert.rejects(
      f.wallet.put(proof, h(10), 0, {
        ...input,
        recipients: [
          { deviceId: h(55), wrappedKey: input.recipients[0]!.wrappedKey },
        ],
      }),
    );
    f.repository.failAfter = 1;
    await assert.rejects(f.wallet.put(proof, h(10), 0, input));
    f.repository.failAfter = null;
    assert.equal((await f.wallet.list(proof)).items.length, 0);
    assert.equal((await f.wallet.audit(proof)).items.length, 0);
    const a = await f.wallet.put(proof, h(10), 0, input);
    assert.equal(a.revision, 1);
    await assert.rejects(f.wallet.rotate(proof, h(11), 0, keyInput(f)));
    const other = authority({
      account: h(999),
      device: f.deviceId,
      session: digest(session.sessionToken),
      epoch: 1,
    });
    await assert.rejects(f.wallet.list(other));
    await f.identity.logout(proof);
    await assert.rejects(f.wallet.list(proof));
  } finally {
    await f.close();
  }
});
test("metadata validation rejects plaintext, invisible labels and oversized/unknown key policies", async () => {
  const f = await fixture();
  try {
    const { proof } = await f.register();
    const input = keyInput(f);
    for (const bad of [
      {
        ...input,
        sealed: Buffer.from("raw secret".repeat(20)).toString("base64"),
      },
      { ...input, label: "fake\u202e" },
      { ...input, algorithm: "AES" },
      { ...input, purposes: ["decrypt"] },
      { ...input, sealed: Buffer.alloc(65537).toString("base64") },
    ])
      await assert.rejects(f.wallet.put(proof, h(10), 0, bad as typeof input));
    assert.equal((await f.wallet.list(proof)).items.length, 0);
  } finally {
    await f.close();
  }
});
test("software proof cannot preempt a hardware device id and a revoked device cannot use a previous session", async () => {
  const f = await fixture();
  try {
    const c = await f.identity.challenge(
      {
        purpose: "register",
        address: "other@ogen-technologies.com",
        deviceId: h(77),
        publicKey: f.publicKey,
        operationId: h(78),
      },
      "proof-ip",
    );
    const signature = Buffer.from(
      f.vault.sign(
        f.material,
        Buffer.from(c.message, "base64"),
        Buffer.from("ogen.cloud.authentication.v1"),
      ),
    ).toString("base64");
    await assert.rejects(f.identity.complete(c.challengeId, signature));
    const { proof } = await f.register();
    const second = f.vault.generate(f.crypto.MaterialUsage.MlDsa65Private);
    const key = Buffer.from(
      f.vault.publicKey(second, f.crypto.MaterialUsage.MlDsa65Private),
    ).toString("base64");
    const secondId = digest(Buffer.from(key, "base64"));
    await assert.rejects(
      f.identity.enrollDevice(proof, secondId, key, "Second appareil"),
    );
    await f.enroll(proof, second, key, "Second appareil");
    const challenge = await f.identity.challenge(
      {
        purpose: "login",
        address: "user@ogen-technologies.com",
        deviceId: secondId,
        publicKey: key,
        operationId: h(80),
      },
      "proof-ip",
    );
    const signature2 = Buffer.from(
      f.vault.sign(
        second,
        Buffer.from(challenge.message, "base64"),
        Buffer.from("ogen.cloud.authentication.v1"),
      ),
    ).toString("base64");
    const session = await f.identity.complete(
      challenge.challengeId,
      signature2,
    );
    const secondProof = await f.identity.authenticate(session.sessionToken);
    await f.identity.revokeDevice(proof, secondId);
    await assert.rejects(f.wallet.list(secondProof));
    await assert.rejects(f.identity.authenticate(session.sessionToken));
    f.vault.destroyHandle(second);
  } finally {
    await f.close();
  }
});
test("rewrap can restrict exports and recipients; an old idempotent export never bypasses the current custody policy", async () => {
  const f = await fixture();
  try {
    const { proof } = await f.register();
    const input = keyInput(f);
    await f.wallet.put(proof, h(10), 0, input);
    await f.wallet.exportEnvelope(proof, h(11), 1, input.keyId, 1);
    await f.wallet.rewrap(proof, h(12), 2, { ...input, exportable: false });
    await assert.rejects(
      f.wallet.exportEnvelope(proof, h(11), 1, input.keyId, 1),
    );
    assert.equal((await f.wallet.versions(proof, input.keyId)).items.length, 2);
    await assert.rejects(
      f.wallet.rewrap(proof, h(13), 3, { ...input, fingerprint: h(66) }),
    );
    const second = f.vault.generate(f.crypto.MaterialUsage.MlDsa65Private);
    const key = Buffer.from(
      f.vault.publicKey(second, f.crypto.MaterialUsage.MlDsa65Private),
    ).toString("base64");
    const secondId = digest(Buffer.from(key, "base64"));
    await f.enroll(proof, second, key, "Destinataire");
    await f.wallet.rewrap(proof, h(14), 3, {
      ...input,
      recipients: [
        { deviceId: secondId, wrappedKey: input.recipients[0]!.wrappedKey },
      ],
    });
    await assert.rejects(
      f.wallet.exportEnvelope(proof, h(11), 1, input.keyId, 1),
    );
    f.vault.destroyHandle(second);
  } finally {
    await f.close();
  }
});
test("a longer-lived rotation never resurrects export of an expired historical key version", async () => {
  const f = await fixture();
  try {
    const { proof } = await f.register();
    const input = { ...keyInput(f), expiresAt: 1794760001 };
    await f.wallet.put(proof, h(10), 0, input);
    const next = keyInput(f, input.keyId, 2);
    await f.wallet.rotate(proof, h(11), 1, next);
    f.setTime(1794760002);
    await assert.rejects(
      f.wallet.exportEnvelope(proof, h(12), 2, input.keyId, 1),
    );
    assert.equal(
      (await f.wallet.exportEnvelope(proof, h(13), 2, input.keyId, 2)).sealed,
      next.sealed,
    );
  } finally {
    await f.close();
  }
});

test("portable v2 separates ciphertext synchronization from raw export and rechecks the current recipient policy", async () => {
  const f = await fixture();
  try {
    const { proof, session } = await f.register(),
      receiving = f.vault.generate(f.crypto.MaterialUsage.MlKem768Private),
      publicKey = Buffer.from(
        f.vault.publicKey(receiving, f.crypto.MaterialUsage.MlKem768Private),
      ).toString("base64"),
      original = portableFixture(f, session.accountId, h(301), [
        { id: f.deviceId, publicKey },
      ]),
      value = {
        envelope: original.encoded,
        label: "Clé portable",
        notBefore: 0,
        expiresAt: 0,
        receivingPublic: publicKey,
      };
    const result = await f.wallet.putPortable(
      proof,
      h(302),
      0,
      "create",
      value,
    );
    assert.equal(result.revision, 1);
    const receipt = await f.wallet.operation(proof, h(302));
    assert.equal(receipt.found, true);
    assert.equal(
      "requestDigest" in receipt && receipt.requestDigest,
      digest(
        stable({
          operationId: h(302),
          expectedRevision: 0,
          mode: "create",
          ...value,
        }),
      ),
    );
    const download = await f.wallet.portableEnvelope(
      proof,
      h(303),
      1,
      h(301),
      1,
    );
    assert.equal(download.envelope, original.encoded);
    assert.equal((download.key as Record<string, unknown>).exportable, false);
    const second = f.vault.generate(f.crypto.MaterialUsage.MlDsa65Private),
      secondPublic = Buffer.from(
        f.vault.publicKey(second, f.crypto.MaterialUsage.MlDsa65Private),
      ).toString("base64"),
      other = await f.enroll(proof, second, secondPublic, "Second appareil");
    const next = portableFixture(
      f,
      session.accountId,
      h(301),
      [{ id: other.deviceId, publicKey: other.receivingPublic }],
      { original },
    );
    await f.wallet.putPortable(proof, h(304), 2, "rewrap", {
      ...value,
      envelope: next.encoded,
    });
    await assert.rejects(
      f.wallet.portableEnvelope(proof, h(303), 1, h(301), 1),
    );
    const damaged = Buffer.from(next.bytes);
    damaged[damaged.length - 1] = (damaged[damaged.length - 1] ?? 0) ^ 1;
    await assert.rejects(
      f.wallet.putPortable(proof, h(305), 3, "rewrap", {
        ...value,
        envelope: damaged.toString("base64"),
      }),
    );
    const versions = await f.wallet.versions(proof, h(301));
    assert.equal(versions.items.length, 2);
    assert.equal(
      (versions.items[1] as { materialVersion: number }).materialVersion,
      1,
    );
    assert.equal(
      (versions.items[1] as { envelopeRevision: number }).envelopeRevision,
      2,
    );
  } finally {
    await f.close();
  }
});
test("owner-only recovery proves both private credentials, revokes old devices and transfers portable material", async () => {
  const f = await fixture();
  try {
    const { proof, session } = await f.register(),
      recovery = recoveryFixture(f, session.accountId);
    const installed = await f.identity.recoveryInstall(
      proof,
      h(410),
      recovery.kit,
      recovery.message,
      recovery.signature,
    );
    assert.equal(installed.active, true);
    assert.equal((await f.identity.recoveryStatus(proof)).available, true);
    const ownReceiving = f.vault.generate(
        f.crypto.MaterialUsage.MlKem768Private,
      ),
      ownPublic = Buffer.from(
        f.vault.publicKey(ownReceiving, f.crypto.MaterialUsage.MlKem768Private),
      ).toString("base64"),
      source = portableFixture(
        f,
        session.accountId,
        h(411),
        [
          { id: f.deviceId, publicKey: ownPublic },
          {
            id: digest(recovery.receivingPublic),
            publicKey: recovery.receivingPublic.toString("base64"),
          },
        ],
        { policy: 7 },
      );
    await f.wallet.putPortable(proof, h(412), 0, "create", {
      envelope: source.encoded,
      label: "Sauvegarde personnelle",
      notBefore: 0,
      expiresAt: 0,
      receivingPublic: ownPublic,
    });
    const newSigning = f.vault.generate(f.crypto.MaterialUsage.MlDsa65Private),
      publicKey = Buffer.from(
        f.vault.publicKey(newSigning, f.crypto.MaterialUsage.MlDsa65Private),
      ).toString("base64"),
      newReceiving = f.vault.generate(f.crypto.MaterialUsage.MlKem768Private),
      receivingPublic = Buffer.from(
        f.vault.publicKey(newReceiving, f.crypto.MaterialUsage.MlKem768Private),
      ).toString("base64"),
      deviceId = digest(Buffer.from(publicKey, "base64"));
    const c = await f.identity.recoveryChallenge(
        "user@ogen-technologies.com",
        h(413),
        { deviceId, publicKey, receivingPublic, label: "Après perte" },
        "fixture-ip",
      ),
      message = Buffer.from(c.message, "base64"),
      recoveryProof = Buffer.from(
        f.vault.sign(
          recovery.authentication,
          message,
          Buffer.from("ogen.cloud.recovery.proof.v2"),
        ),
      ).toString("base64"),
      deviceProof = Buffer.from(
        f.vault.sign(
          newSigning,
          message,
          Buffer.from("ogen.cloud.device.approval.v2"),
        ),
      ).toString("base64");
    await assert.rejects(
      f.identity.recoveryComplete(c.challengeId, deviceProof, deviceProof),
    );
    await f.identity.recoveryComplete(
      c.challengeId,
      recoveryProof,
      deviceProof,
    );
    await assert.rejects(
      f.identity.recoveryComplete(c.challengeId, recoveryProof, deviceProof),
    );
    await assert.rejects(f.identity.authenticate(session.sessionToken));
    await assert.rejects(f.wallet.list(proof));
    const login = await f.identity.challenge(
        {
          purpose: "login",
          address: "user@ogen-technologies.com",
          deviceId,
          operationId: h(414),
          publicKey,
        },
        "fixture-new",
      ),
      signed = Buffer.from(
        f.vault.sign(
          newSigning,
          Buffer.from(login.message, "base64"),
          Buffer.from("ogen.cloud.authentication.v1"),
        ),
      ).toString("base64"),
      newSession = await f.identity.complete(login.challengeId, signed),
      newProof = await f.identity.authenticate(newSession.sessionToken);
    const fetched = await f.wallet.portableEnvelope(
      newProof,
      h(415),
      1,
      h(411),
      1,
    );
    assert.equal(fetched.envelope, source.encoded);
    const recipient = source.recipients[1]!,
      start = 8 + 112 + 4 + 4 + 32 + 4 + source.material.length + 1 + 1236,
      aad = Buffer.concat([
        Buffer.from("ogen.cloud.portfolio.wrap.v2"),
        source.descriptor,
        b32(source.revision),
        Buffer.from([7]),
        Buffer.from(digest(source.material), "hex"),
        Buffer.from(recipient.id, "hex"),
        b32(1),
        Buffer.from(digest(recovery.receivingPublic), "hex"),
      ]),
      shared = f.vault.decapsulate(
        recovery.receiving,
        source.bytes.subarray(start + 68, start + 1156),
      ),
      wrap = f.vault.hkdfSha3_512(
        [shared],
        Buffer.from(session.accountId, "hex"),
        aad,
        f.crypto.MaterialUsage.SealingKey,
      ),
      recoveredDek = f.vault.unseal(
        source.bytes.subarray(start + 1156, start + 1236),
        wrap,
        f.crypto.MaterialUsage.SealingKey,
        aad,
      ),
      recoveredKey = f.vault.unseal(
        source.material,
        recoveredDek,
        f.crypto.MaterialUsage.MlDsa65Private,
        source.descriptor,
      );
    assert.equal(
      digest(
        f.vault.publicKey(recoveredKey, f.crypto.MaterialUsage.MlDsa65Private),
      ),
      source.fingerprint,
    );
    const transferred = portableFixture(
      f,
      session.accountId,
      h(411),
      [
        { id: deviceId, publicKey: receivingPublic },
        {
          id: digest(recovery.receivingPublic),
          publicKey: recovery.receivingPublic.toString("base64"),
        },
      ],
      {
        original: source,
        signer: recovery.authentication,
        policy: 7,
        dek: recoveredDek,
      },
    );
    await f.wallet.putPortable(newProof, h(416), 2, "rewrap", {
      envelope: transferred.encoded,
      label: "Sauvegarde personnelle",
      notBefore: 0,
      expiresAt: 0,
      receivingPublic,
    });
    assert.equal((await f.wallet.versions(newProof, h(411))).items.length, 2);
    const events = await f.identity.identityAudit(newProof);
    assert(events.items.some((e) => e.event === "account.recovered"));
  } finally {
    await f.close();
  }
});
test("recovery revocation checks epoch/digest and denies challenges already issued before revocation", async () => {
  const f = await fixture();
  try {
    const { proof, session } = await f.register(),
      r = recoveryFixture(f, session.accountId);
    await f.identity.recoveryInstall(
      proof,
      h(501),
      r.kit,
      r.message,
      r.signature,
    );
    const signing = f.vault.generate(f.crypto.MaterialUsage.MlDsa65Private),
      publicKey = Buffer.from(
        f.vault.publicKey(signing, f.crypto.MaterialUsage.MlDsa65Private),
      ).toString("base64"),
      receiver = f.vault.generate(f.crypto.MaterialUsage.MlKem768Private),
      receivingPublic = Buffer.from(
        f.vault.publicKey(receiver, f.crypto.MaterialUsage.MlKem768Private),
      ).toString("base64"),
      device = {
        deviceId: digest(Buffer.from(publicKey, "base64")),
        publicKey,
        receivingPublic,
        label: "Candidate",
      };
    const c = await f.identity.recoveryChallenge(
        "user@ogen-technologies.com",
        h(502),
        device,
        "fixture-revocation",
      ),
      message = Buffer.from(c.message, "base64"),
      recoverySignature = Buffer.from(
        f.vault.sign(
          r.authentication,
          message,
          Buffer.from("ogen.cloud.recovery.proof.v2"),
        ),
      ).toString("base64"),
      deviceSignature = Buffer.from(
        f.vault.sign(
          signing,
          message,
          Buffer.from("ogen.cloud.device.approval.v2"),
        ),
      ).toString("base64");
    await assert.rejects(f.identity.recoveryRevoke(proof, 2, r.kitDigest));
    await assert.rejects(f.identity.recoveryRevoke(proof, 1, h(599)));
    assert.equal(
      (await f.identity.recoveryRevoke(proof, 1, r.kitDigest)).active,
      false,
    );
    await assert.rejects(
      f.identity.recoveryComplete(
        c.challengeId,
        recoverySignature,
        deviceSignature,
      ),
    );
    await assert.rejects(
      f.identity.recoveryChallenge(
        "user@ogen-technologies.com",
        h(503),
        device,
        "fixture-revocation",
      ),
    );
    assert.equal(
      (await f.identity.recoveryRevoke(proof, 1, r.kitDigest)).active,
      false,
    );
    assert.equal(
      (await f.identity.authenticate(session.sessionToken)) !== undefined,
      true,
    );
  } finally {
    await f.close();
  }
});
