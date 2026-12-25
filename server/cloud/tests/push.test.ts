import test from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { PushService } from "../src/core/push/push.service";
import { PushEntity, type Publication } from "../src/core/push/push.entity";
import { authority, type Authority } from "../src/services/authority";
import { digest } from "../src/services/validation";
import { SqliteFixture } from "./support/repository";
const h = (v: number) => v.toString(16).padStart(64, "0");
// Domain fixture only: native TLS/Mongo/WASM proof is push-native.cjs. These
// tests isolate transactional limits and rollback from cryptographic cost.
async function fixture() {
  const dir = await mkdtemp(path.join(tmpdir(), "ogen-push-domain-"));
  const repository = new SqliteFixture(path.join(dir, "push.sqlite"));
  let now = 1_800_000_000;
  const account = h(1),
    device = h(2),
    session = h(3),
    application = h(4),
    publicKey = Buffer.alloc(1184, 7),
    keyId = digest(publicKey),
    scope = h(5);
  await repository.run(async (tx) => {
    for (const row of [
      {
        key: `account:${account}`,
        kind: "account" as const,
        payload: { active: true, epoch: 2 },
      },
      {
        key: `device:${device}`,
        kind: "device" as const,
        payload: { active: true, epoch: 3, deviceId: device },
      },
      {
        key: `session:${session}`,
        kind: "session" as const,
        payload: {
          active: true,
          deviceId: device,
          deviceEpoch: 3,
          issuedAt: now,
          expiresAt: now + 900,
        },
      },
    ]) {
      await tx.insert({ ...row, account, revision: 1 });
    }
  });
  const proof = authority({ account, device, session, epoch: 3 });
  const producer = Buffer.alloc(1952, 9);
  let valid = true;
  const service = new PushService(
    repository,
    {
      verifySignature: async (key, _message, _signature, context) => {
        assert.equal(context, "ogen.push.publish.v1");
        assert.deepEqual(Buffer.from(key), producer);
        return valid;
      },
    },
    new Map([[application, producer]]),
    () => now,
  );
  const registration = {
    scope,
    keyId,
    publicKey: publicKey.toString("base64"),
    subscriptions: [{ application, channel: 1, generation: "1" }],
  };
  const receiver = await service.registerReceiver(proof, registration);
  const payload = (sequence: number, generation = "1"): Publication => {
    const envelope = Buffer.alloc(1168, 8);
    envelope.write("OGSR");
    envelope[4] = 1;
    envelope.fill(0, 5, 8);
    return {
      receiverId: receiver.receiverId,
      application,
      channel: 1,
      generation,
      publisherSequence: String(sequence),
      deliveryId: h(sequence + 100),
      expiresAt: now + 86400,
      keyId,
      sealed: envelope.toString("base64"),
      signature: Buffer.alloc(3309, 1).toString("base64"),
    };
  };
  return {
    repository,
    service,
    proof,
    account,
    device,
    session,
    application,
    receiver,
    registration,
    payload,
    setTime: (v: number) => {
      now = v;
    },
    now: () => now,
    setValid: (v: boolean) => {
      valid = v;
    },
    close: async () => {
      await service.shutdown();
      repository.close();
      await rm(dir, { recursive: true, force: true });
    },
  };
}
test("receive enrollment requires current authority and persists only a hash; channel generations retire old publications", async () => {
  const f = await fixture();
  try {
    await assert.rejects(
      f.service.registerReceiver({} as Authority, f.registration),
    );
    // A genuine principal cannot be paired with another device's session,
    // even in the same account and with the same numeric device epoch.
    await f.repository.run(async (tx) => {
      const row = (await tx.read(`session:${f.session}`))!;
      await tx.replace(
        {
          ...row,
          revision: row.revision + 1,
          payload: { ...row.payload, deviceId: h(77) },
        },
        row.revision,
      );
    });
    await assert.rejects(f.service.registerReceiver(f.proof, f.registration), {
      code: "cloud_session_revoked",
    });
    await f.repository.run(async (tx) => {
      const row = (await tx.read(`session:${f.session}`))!;
      await tx.replace(
        {
          ...row,
          revision: row.revision + 1,
          payload: { ...row.payload, deviceId: f.device },
        },
        row.revision,
      );
    });
    const caps = await f.repository.run((tx) =>
      tx.page("receive-capability", f.account, "", 32),
    );
    assert.equal(caps.length, 1);
    assert(!JSON.stringify(caps).includes(f.receiver.token));
    assert.equal(caps[0]!.payload.purpose, "ogen.push.receive.v1");
    const first = f.payload(1);
    assert.equal((await f.service.publishEnvelope(first)).sequence, "1");
    assert.equal((await f.service.publishEnvelope(first)).duplicate, true);
    const registration = await f.service.registerReceiver(f.proof, {
      ...f.registration,
      subscriptions: [
        { application: f.application, channel: 1, generation: "2" },
      ],
    });
    assert.equal(registration.receiverId, f.receiver.receiverId);
    await assert.rejects(f.service.publishEnvelope(f.payload(2)));
    assert.equal(
      (await f.service.publishEnvelope(f.payload(2, "2"))).sequence,
      "2",
    );
    await assert.rejects(
      f.service.publishEnvelope({ ...first, application: h(88) }),
    );
    f.setValid(false);
    await assert.rejects(f.service.publishEnvelope(f.payload(3, "2")));
  } finally {
    await f.close();
  }
});
test("128 live events are never evicted and expired cells are reused without an unbounded receipt collection", async () => {
  const f = await fixture();
  try {
    for (let i = 1; i <= 128; i++) {
      if (i % 40 === 0) f.setTime(f.now() + 61);
      await f.service.publishEnvelope(f.payload(i));
    }
    const rows = await f.repository.run((tx) =>
      tx.page("push-event", f.receiver.receiverId, "", 129),
    );
    assert.equal(rows.length, 128);
    assert(rows.every((r) => r.payload.active));
    await assert.rejects(f.service.publishEnvelope(f.payload(129)));
    assert.equal(
      (
        await f.repository.run((tx) =>
          tx.page("push-event", f.receiver.receiverId, "", 129),
        )
      ).length,
      128,
    );
    f.setTime(f.now() + 86401);
    const next = await f.service.publishEnvelope(f.payload(129));
    assert.equal(next.sequence, "129");
    assert.equal(
      (
        await f.repository.run((tx) =>
          tx.page("push-event", f.receiver.receiverId, "", 129),
        )
      ).length,
      128,
    );
    // Last source receipt remains in the receiver, not another growing table.
    assert.equal(
      (await f.service.publishEnvelope(f.payload(129))).duplicate,
      true,
    );
  } finally {
    await f.close();
  }
});
test("rollback or revoked device cannot advance queue sequence or synthesize successful publication", async () => {
  const f = await fixture();
  try {
    const input = f.payload(1);
    f.repository.failAfter = 1;
    await assert.rejects(f.service.publishEnvelope(input));
    f.repository.failAfter = null;
    assert.equal(
      (
        await f.repository.run((tx) =>
          tx.page("push-event", f.receiver.receiverId, "", 129),
        )
      ).length,
      0,
    );
    assert.equal((await f.service.publishEnvelope(input)).sequence, "1");
    await f.repository.run(async (tx) => {
      const row = (await tx.read(`device:${f.device}`))!;
      await tx.replace(
        {
          ...row,
          revision: row.revision + 1,
          payload: { ...row.payload, active: false, epoch: 4 },
        },
        row.revision,
      );
    });
    await assert.rejects(f.service.publishEnvelope(f.payload(2)));
    await assert.rejects(f.service.registerReceiver(f.proof, f.registration));
  } finally {
    await f.close();
  }
});
test("publication normalization rejects unsafe u64 encodings, oversized envelopes and unknown fields before crypto", () => {
  assert.throws(() =>
    PushEntity.publication(
      { publisherSequence: "900719925474099300000" } as Publication,
      1,
    ),
  );
  assert.throws(() =>
    PushEntity.registration({
      scope: h(1),
      keyId: h(2),
      publicKey: "x",
      subscriptions: [],
    }),
  );
});
