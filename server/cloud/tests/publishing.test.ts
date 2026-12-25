import test from "node:test";
import assert from "node:assert/strict";
import { generateKeyPairSync } from "node:crypto";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import Gen, {
  enforceRouteContract,
  type TController,
} from "@ogen-technologies/gen-node";
import {
  buildSignedHeaders,
  ensureVerifiedSignedMicroserviceRequest,
} from "@ogen-technologies/gen-node/microservices";
import { IdentityService } from "../src/core/identity/identity.service";
import { WalletService } from "../src/core/wallet/wallet.service";
import { PublishingService } from "../src/core/publishing/publishing.service";
import {
  PUBLISHING_CONTEXT,
  type Operation,
} from "../src/core/publishing/publishing.entity";
import { storeCaller } from "../src/core/publishing/publishing.authority";
import { WasmVerifier } from "../src/services/crypto/verifier";
import { digest } from "../src/services/validation";
import { SqliteFixture } from "./support/repository";
import { engine } from "./support/engine";
import "../src/core/publishing/_controllers/publishing.ctrl";
const h = (n: number) => n.toString(16).padStart(64, "0"),
  audience = "https://store.ogen.test";
async function signedCaller() {
  const pair = generateKeyPairSync("ed25519"),
    seen = new Set<string>();
  const security = {
    type: "ed25519" as const,
    keyId: "test-store",
    privateKey: pair.privateKey
      .export({ type: "pkcs8", format: "pem" })
      .toString(),
    publicKey: pair.publicKey
      .export({ type: "spki", format: "pem" })
      .toString(),
  };
  const body = { test: true },
    headers = buildSignedHeaders({
      method: "POST",
      path: "/publishing/introspect",
      body,
      serviceName: "ogen-store",
      targetService: "ogen-cloud",
      envelopeVersion: 2,
      security,
    });
  const request = {
    method: "POST",
    path: "/publishing/introspect",
    originalUrl: "/publishing/introspect",
    body,
    headers,
  };
  const verify = (r: typeof request) =>
    ensureVerifiedSignedMicroserviceRequest({
      request: r,
      trustedCallers: { "ogen-store": security },
      expectedAudience: "ogen-cloud",
      allowLegacyV1: false,
      requireTargetAudience: true,
      requireDistributedNonce: true,
      reserveNonce: (key) => {
        if (seen.has(key)) return false;
        seen.add(key);
        return true;
      },
    });
  await verify(request);
  assert.throws(() =>
    storeCaller({ ...request, signedCaller: "ogen-store" }, ["ogen-store"]),
  );
  await assert.rejects(verify({ ...request }));
  assert.throws(() => storeCaller(request, ["other-store"]));
  return storeCaller(request, ["ogen-store"]);
}
async function fixture() {
  const directory = await mkdtemp(path.join(tmpdir(), "ogen-publishing-")),
    repository = new SqliteFixture(path.join(directory, "records.sqlite")),
    verifier = new WasmVerifier(),
    e = await engine(),
    vault = new e.GenCypherVaultWasm();
  let now = 1794760000;
  const identity = new IdentityService(
      repository,
      verifier,
      async () => false,
      "https://cloud.ogen.test",
      () => now,
      "device-key",
    ),
    wallet = new WalletService(repository, () => now, verifier),
    service = new PublishingService(repository, verifier, audience, () => now);
  const material = vault.generate(e.MaterialUsage.MlDsa65Private),
    publicKey = Buffer.from(
      vault.publicKey(material, e.MaterialUsage.MlDsa65Private),
    ).toString("base64"),
    deviceId = digest(Buffer.from(publicKey, "base64"));
  const challenge = await identity.challenge(
    {
      purpose: "register",
      address: "publisher@ogen-technologies.com",
      operationId: h(1),
      publicKey,
      deviceId,
    },
    "fixture-ip",
  );
  const signature = Buffer.from(
    vault.sign(
      material,
      Buffer.from(challenge.message, "base64"),
      Buffer.from("ogen.cloud.authentication.v1"),
    ),
  ).toString("base64");
  const session = await identity.complete(challenge.challengeId, signature),
    proof = await identity.authenticate(session.sessionToken);
  const publisherKey = vault.generate(e.MaterialUsage.MlDsa65Private),
    publisherPublic = Buffer.from(
      vault.publicKey(publisherKey, e.MaterialUsage.MlDsa65Private),
    ).toString("base64"),
    publisher = digest(Buffer.from(publisherPublic, "base64")),
    recovery = vault.generate(e.MaterialUsage.SealingKey);
  const sealed = Buffer.from(
    vault.seal(publisherKey, recovery, Buffer.from("publishing-fixture")),
  ).toString("base64");
  await wallet.put(proof, h(2), 0, {
    keyId: h(3),
    label: "Publisher",
    algorithm: "ML-DSA-65",
    purposes: ["sign", "verify"],
    fingerprint: publisher,
    origin: "generated",
    sealed,
    recipients: [
      { deviceId, wrappedKey: Buffer.alloc(32, 7).toString("base64") },
    ],
    notBefore: 0,
    expiresAt: 0,
    exportable: false,
  });
  async function prove(op = h(4), context = PUBLISHING_CONTEXT) {
    const proposal = await service.keyChallenge(proof, {
      keyId: h(3),
      keyVersion: 1,
      publicKey: publisherPublic,
      label: "Publisher",
      operationId: op,
    });
    const signature = Buffer.from(
      vault.sign(
        publisherKey,
        Buffer.from(proposal.message, "base64"),
        Buffer.from(context),
      ),
    ).toString("base64");
    return { proposal, signature };
  }
  async function grant(
    operations: Operation[] = [
      "enroll",
      "stage",
      "submit",
      "reconcile",
      "withdraw",
    ],
    token = h(8),
  ) {
    const { proposal, signature } = await prove();
    await service.keyComplete(proof, proposal.challengeId, signature);
    const input = {
      token,
      publisher,
      keyVersion: 1,
      expiresAt: now + 300,
      operations,
    };
    return { input, view: await service.issue(proof, input), token };
  }
  return {
    repository,
    verifier,
    identity,
    wallet,
    service,
    proof,
    session,
    publisher,
    publicKey: publisherPublic,
    prove,
    grant,
    advance: (seconds: number) => {
      now += seconds;
    },
    now: () => now,
    close: async () => {
      vault.destroy();
      await verifier.close();
      repository.close();
      await rm(directory, { recursive: true, force: true });
    },
  };
}
test("publisher proof is domain-bound, single-use and checked against the real account key", async () => {
  const f = await fixture();
  try {
    const wrong = await f.prove(
      h(40),
      "ogen.cloud.authentication.v1" as typeof PUBLISHING_CONTEXT,
    );
    await assert.rejects(
      f.service.keyComplete(
        f.proof,
        wrong.proposal.challengeId,
        wrong.signature,
      ),
    );
    await assert.rejects(
      f.service.keyComplete(
        f.proof,
        wrong.proposal.challengeId,
        wrong.signature,
      ),
    );
    const good = await f.prove();
    assert.equal(
      (await f.service.keyComplete(
        f.proof,
        good.proposal.challengeId,
        good.signature,
      ))!.publisher,
      f.publisher,
    );
    await assert.rejects(
      f.service.keyComplete(f.proof, good.proposal.challengeId, good.signature),
    );
    await assert.rejects(
      f.service.keyChallenge(f.proof, {
        keyId: h(3),
        keyVersion: 2,
        publicKey: f.publicKey,
        label: "Publisher",
        operationId: h(41),
      }),
    );
    await assert.rejects(
      f.service.keyChallenge({} as typeof f.proof, {
        keyId: h(3),
        keyVersion: 1,
        publicKey: f.publicKey,
        label: "Publisher",
        operationId: h(42),
      }),
    );
  } finally {
    await f.close();
  }
});
test("signed Store transport, exact grant audience/scope, immutable operation receipts and revocation are enforced", async () => {
  const f = await fixture();
  try {
    const g = await f.grant(["stage", "reconcile"]),
      caller = await signedCaller();
    assert.deepEqual(
      await f.service.introspect(g.token, audience, caller),
      g.view,
    );
    await assert.rejects(
      f.service.introspect(g.token, "https://other.ogen.test", caller),
    );
    await assert.rejects(
      f.service.introspect(g.token, audience, {} as typeof caller),
    );
    await assert.rejects(
      f.service.admit(g.token, audience, h(10), "submit", h(11), caller),
    );
    const a = await f.service.admit(
      g.token,
      audience,
      h(12),
      "stage",
      h(13),
      caller,
    );
    assert.equal(a.expiresAt - a.admittedAt, 15);
    assert.deepEqual(
      await f.service.admit(g.token, audience, h(12), "stage", h(13), caller),
      a,
    );
    await assert.rejects(
      f.service.admit(g.token, audience, h(12), "stage", h(14), caller),
    );
    assert(!JSON.stringify(await f.service.list(f.proof)).includes(g.token));
    const stored = await f.repository.run((tx) =>
      tx.read(`publishing-grant:${g.view.grantId}`),
    );
    assert(!JSON.stringify(stored).includes(g.token));
    assert.deepEqual(await f.service.revoke(f.proof, g.view.grantId, 1), {
      grantId: g.view.grantId,
      epoch: 2,
      revoked: true,
    });
    await assert.rejects(
      f.service.admit(g.token, audience, h(12), "stage", h(13), caller),
    );
    await assert.rejects(f.service.issue(f.proof, g.input));
  } finally {
    await f.close();
  }
});
test("logout and wallet revocation invalidate publisher credentials, expiry does not refresh an old admission", async () => {
  const f = await fixture();
  try {
    const g = await f.grant(),
      caller = await signedCaller();
    await f.service.admit(g.token, audience, h(20), "stage", h(21), caller);
    f.advance(16);
    await assert.rejects(
      f.service.admit(g.token, audience, h(20), "stage", h(21), caller),
    );
    await f.wallet.revoke(f.proof, h(22), 1, h(3), "Retired");
    await assert.rejects(f.service.introspect(g.token, audience, caller));
    await f.identity.logout(f.proof);
    await assert.rejects(f.service.list(f.proof));
  } finally {
    await f.close();
  }
});
test("expired grants release live capacity while token tombstones and per-grant operation bounds remain enforced", async () => {
  const f = await fixture();
  try {
    const first = await f.grant(["stage"], h(900)),
      caller = await signedCaller();
    await f.service.revoke(f.proof, first.view.grantId, first.view.epoch);
    for (let i = 0; i < 300; i++) {
      await f.service.issue(f.proof, {
        token: h(1000 + i),
        publisher: f.publisher,
        keyVersion: 1,
        expiresAt: f.now() + 1,
        operations: ["stage"],
      });
      f.advance(2);
    }
    assert.equal((await f.service.list(f.proof)).grants.length, 0);
    await assert.rejects(
      f.service.issue(f.proof, {
        ...first.input,
        expiresAt: f.now() + 60,
      }),
    );
    const live = [];
    for (let i = 0; i < 16; i++) {
      const token = h(2000 + i);
      await f.service.issue(f.proof, {
        token,
        publisher: f.publisher,
        keyVersion: 1,
        expiresAt: f.now() + 60,
        operations: ["stage"],
      });
      live.push(token);
    }
    assert.equal((await f.service.list(f.proof)).grants.length, 16);
    await assert.rejects(
      f.service.issue(f.proof, {
        token: h(3000),
        publisher: f.publisher,
        keyVersion: 1,
        expiresAt: f.now() + 60,
        operations: ["stage"],
      }),
    );
    const permits = [];
    for (let i = 0; i < 64; i++)
      permits.push(
        await f.service.admit(
          live[0]!,
          audience,
          h(4000 + i),
          "stage",
          h(5000 + i),
          caller,
        ),
      );
    await assert.rejects(
      f.service.admit(live[0]!, audience, h(6000), "stage", h(6001), caller),
    );
    assert.deepEqual(
      await f.service.admit(
        live[0]!,
        audience,
        h(4000),
        "stage",
        h(5000),
        caller,
      ),
      permits[0],
    );
  } finally {
    await f.close();
  }
});
test("publisher routes preserve native user bearer and signed internal boundaries", async () => {
  const routes = (Gen.controllers as TController[]).filter((c) =>
    c.route.contract?.operationId?.startsWith("cloud.publishing."),
  );
  assert.equal(routes.length, 7);
  for (const controller of routes) {
    const internal = controller.route.contract!.exposure === "internal";
    assert.equal(
      controller.route.contract!.auth,
      internal ? "anonymous" : "bearer",
    );
    await assert.rejects(
      enforceRouteContract({
        gen: {
          identity: { service: { verifyBearer: async () => false } },
        } as unknown as typeof Gen.node,
        controller,
        request: {
          headers: { authorization: "Bearer " + h(1) },
          query: {},
          params: {},
          body: {},
          principal: { subject: "forged" },
          adminActorUserUid: "forged",
        },
      }),
    );
  }
});
