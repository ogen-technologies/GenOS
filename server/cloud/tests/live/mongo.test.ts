/** Opt-in real dependency gate. No environment means a failed prerequisite,
 * never a skipped success. Only the explicitly created loopback scratch DB is
 * changed; no deployment URI or personal account is accepted. */
import test from "node:test";
import assert from "node:assert/strict";
import { readFile, stat } from "node:fs/promises";
import { randomBytes } from "node:crypto";
import { createRequire } from "node:module";
import Gen from "@ogen-technologies/gen-node";
import type { IDataRepository } from "@ogen-technologies/gen-node/data";
import model from "../../src/services/persistence/model";
import { MongoRepository } from "../../src/services/persistence/mongo";
import { IdentityService } from "../../src/core/identity/identity.service";
import { WalletService } from "../../src/core/wallet/wallet.service";
import { WasmVerifier } from "../../src/services/crypto/verifier";
import { digest } from "../../src/services/validation";
import {
  portableFixture,
  recoveryFixture,
  type CryptoFixture,
} from "../support/portable";
const localRequire = createRequire(__filename);
const h = (n: number) => n.toString(16).padStart(64, "0");
type Native = {
  db: {
    db: { command(body: object): Promise<Record<string, unknown>> };
    dropDatabase(): Promise<void>;
  };
  collection: {
    watch(
      pipeline: object[],
      options: object,
    ): {
      tryNext(): Promise<unknown>;
      next(): Promise<{ operationType: string }>;
      close(): Promise<void>;
    };
  };
};
test("real published Mongo adapter: indexes, majority transactions, portable recovery, change stream and revocation fence", async () => {
  const file = process.env.GEN_CLOUD_TEST_INFRA_FILE;
  if (!file)
    throw new Error(
      "GEN_CLOUD_TEST_INFRA_FILE required: isolated loopback fixture only",
    );
  const meta = await stat(file);
  assert(meta.isFile() && (meta.mode & 0o077) === 0);
  const input = JSON.parse(await readFile(file, "utf8")),
    values = input.env as Record<string, string>;
  assert.equal(values.MONGO_CLOUD_HOST, "127.0.0.1");
  assert(/^[0-9]+$/.test(values.MONGO_CLOUD_PORT ?? ""));
  const suffix = randomBytes(8).toString("hex"),
    name = `ogen_cloud_test_${suffix}`;
  const database = Gen.createDatabase({
    name: `cloud_test_${suffix}`,
    type: Gen.DATABASE_TYPES.MONGODB,
    host: "127.0.0.1",
    port: values.MONGO_CLOUD_PORT!,
    database: name,
    username: values.MONGO_CLOUD_USERNAME,
    password: values.MONGO_CLOUD_PASSWORD,
  });
  const verifier = new WasmVerifier();
  let vault: CryptoFixture["vault"] | undefined;
  let native: Native | undefined;
  try {
    await database.ready();
    const mongoModel = database.createModel("CloudRecordTest", model),
      repository = database.createRepository(
        "CloudRecordTest",
        model,
        mongoModel,
      ) as IDataRepository;
    native = repository.native as Native;
    const hello = await native.db.db.command({ hello: 1 });
    assert.equal(typeof hello.setName, "string");
    assert.equal(typeof hello.logicalSessionTimeoutMinutes, "number");
    const storage = new MongoRepository(repository);
    await storage.readiness();
    const crypto = await import("@ogen-technologies/gen-cypher/wasm");
    await crypto.initGenCypherWasm({
      moduleOrPath: await readFile(
        localRequire.resolve(
          "@ogen-technologies/gen-cypher/wasm/gen_cypher_wasm_bg.wasm",
        ),
      ),
    });
    vault = new crypto.GenCypherVaultWasm();
    const signing = vault.generate(crypto.MaterialUsage.MlDsa65Private),
      publicKey = Buffer.from(
        vault.publicKey(signing, crypto.MaterialUsage.MlDsa65Private),
      ).toString("base64"),
      deviceId = digest(Buffer.from(publicKey, "base64"));
    const identity = new IdentityService(
        storage,
        verifier,
        async () => false,
        "https://cloud.ogen.test",
        undefined,
        "device-key",
      ),
      wallet = new WalletService(storage, undefined, verifier),
      challenge = await identity.challenge(
        {
          purpose: "register",
          address: `live_${suffix}@ogen-technologies.com`,
          deviceId,
          publicKey,
          operationId: h(1),
        },
        "fixture-ip",
      ),
      signature = Buffer.from(
        vault.sign(
          signing,
          Buffer.from(challenge.message, "base64"),
          Buffer.from("ogen.cloud.authentication.v1"),
        ),
      ).toString("base64"),
      session = await identity.complete(challenge.challengeId, signature),
      proof = await identity.authenticate(session.sessionToken);
    const fixture = { vault, crypto, material: signing, publicKey },
      recovery = recoveryFixture(fixture, session.accountId);
    await identity.recoveryInstall(
      proof,
      h(2),
      recovery.kit,
      recovery.message,
      recovery.signature,
    );
    const receiver = vault.generate(crypto.MaterialUsage.MlKem768Private),
      receivingPublic = Buffer.from(
        vault.publicKey(receiver, crypto.MaterialUsage.MlKem768Private),
      ).toString("base64"),
      portable = portableFixture(
        fixture,
        session.accountId,
        h(3),
        [
          { id: deviceId, publicKey: receivingPublic },
          {
            id: digest(recovery.receivingPublic),
            publicKey: recovery.receivingPublic.toString("base64"),
          },
        ],
        { policy: 7 },
      );
    await wallet.putPortable(proof, h(4), 0, "create", {
      envelope: portable.encoded,
      label: "Real replica-set fixture",
      notBefore: 0,
      expiresAt: 0,
      receivingPublic,
    });
    const watcher = native.collection.watch(
      [{ $match: { "fullDocument.kind": "rate" } }],
      { fullDocument: "updateLookup", maxAwaitTimeMS: 100, batchSize: 1 },
    );
    try {
      await watcher.tryNext();
      const changed = watcher.next();
      await storage.run((tx) =>
        tx.insert({
          key: `change:${suffix}`,
          kind: "rate",
          account: "system",
          revision: 1,
          payload: { count: 1, expiresAt: Math.floor(Date.now() / 1000) + 60 },
        }),
      );
      assert.equal((await changed).operationType, "insert");
    } finally {
      await watcher.close();
    }
    await assert.rejects(
      storage.run(async (tx) => {
        await tx.insert({
          key: "must-rollback",
          kind: "rate",
          account: "system",
          revision: 1,
          payload: {},
        });
        throw new Error("fixture_rollback");
      }),
    );
    assert.equal(await storage.run((tx) => tx.read("must-rollback")), null);
    const nextSigning = vault.generate(crypto.MaterialUsage.MlDsa65Private),
      nextPublic = Buffer.from(
        vault.publicKey(nextSigning, crypto.MaterialUsage.MlDsa65Private),
      ).toString("base64"),
      nextReceiver = vault.generate(crypto.MaterialUsage.MlKem768Private),
      nextReceiving = Buffer.from(
        vault.publicKey(nextReceiver, crypto.MaterialUsage.MlKem768Private),
      ).toString("base64"),
      nextId = digest(Buffer.from(nextPublic, "base64"));
    const c = await identity.recoveryChallenge(
        `live_${suffix}@ogen-technologies.com`,
        h(5),
        {
          deviceId: nextId,
          publicKey: nextPublic,
          receivingPublic: nextReceiving,
          label: "Recovered fixture",
        },
        "fixture-recovery",
      ),
      message = Buffer.from(c.message, "base64");
    await identity.recoveryComplete(
      c.challengeId,
      Buffer.from(
        vault.sign(
          recovery.authentication,
          message,
          Buffer.from("ogen.cloud.recovery.proof.v2"),
        ),
      ).toString("base64"),
      Buffer.from(
        vault.sign(
          nextSigning,
          message,
          Buffer.from("ogen.cloud.device.approval.v2"),
        ),
      ).toString("base64"),
    );
    await assert.rejects(wallet.list(proof));
    await assert.rejects(identity.authenticate(session.sessionToken));
    const login = await identity.challenge(
        {
          purpose: "login",
          address: `live_${suffix}@ogen-technologies.com`,
          deviceId: nextId,
          publicKey: nextPublic,
          operationId: h(6),
        },
        "fixture-login",
      ),
      logged = await identity.complete(
        login.challengeId,
        Buffer.from(
          vault.sign(
            nextSigning,
            Buffer.from(login.message, "base64"),
            Buffer.from("ogen.cloud.authentication.v1"),
          ),
        ).toString("base64"),
      ),
      current = await identity.authenticate(logged.sessionToken);
    assert.equal((await wallet.list(current)).items.length, 1);
    assert.equal(
      (await wallet.portableEnvelope(current, h(7), 1, h(3), 1)).envelope,
      portable.encoded,
    );
    const second = new MongoRepository(repository);
    assert.equal(
      (
        await second.run((tx) =>
          tx.read(`receipt:${session.accountId}:${h(4)}`),
        )
      )?.payload.requestDigest !== undefined,
      true,
    );
    const before = (await second.run((tx) => tx.read(`device:${nextId}`)))!;
    assert.equal(before.payload.active, true);
    let release!: () => void, entered!: () => void;
    const gate = new Promise<void>((r) => (release = r)),
      ready = new Promise<void>((r) => (entered = r));
    let revoked = false;
    const inFlight = storage.run(async (tx) => {
      await IdentityService.current(tx, current, Math.floor(Date.now() / 1000));
      entered();
      await gate;
      await tx.insert({
        key: "serialized-mutation",
        kind: "rate",
        account: "system",
        revision: 1,
        payload: {},
      });
    });
    await ready;
    const revocation = identity.revokeDevice(current, nextId).then(() => {
      revoked = true;
    });
    await new Promise((r) => setTimeout(r, 40));
    assert.equal(
      revoked,
      false,
      "revocation cannot pass an uncommitted authority fence",
    );
    release();
    await inFlight;
    await revocation;
    await assert.rejects(wallet.list(current));
    assert.equal(
      (await second.run((tx) => tx.read(`account:${session.accountId}`)))
        ?.payload.epoch,
      1,
    );
  } finally {
    vault?.destroy();
    await verifier.close();
    if (native) await native.db.dropDatabase();
    await database.disconnect();
  }
});
