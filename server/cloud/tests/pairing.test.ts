import { engine } from "./support/engine";
import test from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { IdentityService } from "../src/core/identity/identity.service";
import {
  WasmVerifier,
  type SignatureVerifier,
} from "../src/services/crypto/verifier";
import { digest, id, stable } from "../src/services/validation";
import { SqliteFixture } from "./support/repository";
const audience = "https://cloud.ogen.test",
  context = Buffer.from("ogen.cloud.device.approval.v2");
async function fixture() {
  const directory = await mkdtemp(path.join(tmpdir(), "ogen-cloud-pairing-"));
  const repository = new SqliteFixture(path.join(directory, "pairing.sqlite")),
    worker = new WasmVerifier();
  let now = 1794760000,
    afterVerify: undefined | (() => Promise<void>);
  const verifier: SignatureVerifier = {
    verify: async (...args) => {
      const valid = await worker.verify(...args);
      const task = afterVerify;
      afterVerify = undefined;
      await task?.();
      return valid;
    },
  };
  const identity = new IdentityService(
    repository,
    verifier,
    async () => false,
    audience,
    () => now,
    "device-key",
  );
  const crypto = await engine(),
    vault = new crypto.GenCypherVaultWasm();
  const sign = (key: bigint, message: string, signingContext = context) =>
    Buffer.from(
      vault.sign(key, Buffer.from(message, "base64"), signingContext),
    ).toString("base64");
  const newDevice = (label: string) => {
    const signing = vault.generate(crypto.MaterialUsage.MlDsa65Private),
      receiving = vault.generate(crypto.MaterialUsage.MlKem768Private);
    const publicKey = Buffer.from(
      vault.publicKey(signing, crypto.MaterialUsage.MlDsa65Private),
    ).toString("base64");
    const receivingPublic = Buffer.from(
      vault.publicKey(receiving, crypto.MaterialUsage.MlKem768Private),
    ).toString("base64");
    return {
      signing,
      receiving,
      device: {
        deviceId: digest(Buffer.from(publicKey, "base64")),
        publicKey,
        receivingPublic,
        label,
      },
    };
  };
  async function account(name: string) {
    const owned = newDevice("Owner");
    const address = `${name}@ogen-technologies.com`;
    const challenge = await identity.challenge(
      {
        purpose: "register",
        address,
        deviceId: owned.device.deviceId,
        publicKey: owned.device.publicKey,
        operationId: id(),
      },
      "fixture-ip",
    );
    const session = await identity.complete(
      challenge.challengeId,
      sign(
        owned.signing,
        challenge.message,
        Buffer.from("ogen.cloud.authentication.v1"),
      ),
    );
    return {
      ...owned,
      address,
      session,
      proof: await identity.authenticate(session.sessionToken),
    };
  }
  const owner = await account("pairing"),
    candidate = newDevice("Nouveau PC");
  const ticket = id(),
    operationId = id();
  const input = {
    ...candidate.device,
    address: owner.address,
    ticketHash: digest(Buffer.from(ticket, "hex")),
    operationId,
  };
  async function proposed() {
    const challenge = await identity.pairingChallenge(input, "fixture-ip");
    const signature = sign(candidate.signing, challenge.message);
    const accepted = await identity.pairingPropose(
      challenge.challengeId,
      signature,
      ticket,
      "fixture-ip",
    );
    return { challenge, signature, accepted };
  }
  async function approved() {
    const p = await proposed();
    const review = await identity.pairingReview(
      owner.proof,
      p.accepted.code,
      id(),
    );
    const signature = sign(owner.signing, review.message);
    await identity.pairingApprove(
      owner.proof,
      p.accepted.code,
      review.challengeId,
      signature,
    );
    return {
      ...p,
      review,
      approval: signature,
      newSignature: sign(candidate.signing, review.message),
    };
  }
  return {
    identity,
    repository,
    vault,
    owner,
    candidate,
    ticket,
    input,
    operationId,
    account,
    sign,
    proposed,
    approved,
    advance: (seconds: number) => {
      now += seconds;
    },
    afterVerification: (task: () => Promise<void>) => {
      afterVerify = task;
    },
    close: async () => {
      afterVerify = undefined;
      vault.destroy();
      await worker.close();
      repository.close();
      await rm(directory, { recursive: true, force: true });
    },
  };
}

test("pairing binds the target account and public keys, requires explicit double approval, and resumes a lost response without minting a transferred session", async () => {
  const f = await fixture();
  try {
    const p = await f.proposed();
    assert.match(p.accepted.code, /^[a-f0-9]{32}$/);
    const clear = Buffer.from(p.challenge.message, "base64").toString();
    assert(clear.startsWith("OGEN-CLOUD-PAIRING-1\n"));
    const initial = JSON.parse(clear.slice("OGEN-CLOUD-PAIRING-1\n".length));
    assert.equal(stable(initial), clear.slice("OGEN-CLOUD-PAIRING-1\n".length));
    assert.equal(initial.address, f.owner.address);
    assert.equal(initial.audience, audience);
    assert.equal(initial.deviceId, f.candidate.device.deviceId);
    assert.equal(initial.ticketHash, digest(Buffer.from(f.ticket, "hex")));
    assert.equal(
      initial.receivingPublicDigest,
      digest(Buffer.from(f.candidate.device.receivingPublic, "base64")),
    );
    assert.deepEqual(
      await f.identity.pairingPropose(
        p.challenge.challengeId,
        p.signature,
        f.ticket,
        "fixture-ip",
      ),
      p.accepted,
    );
    const before = await f.identity.pairingStatus(f.ticket, "fixture-ip");
    assert.equal(before.state, "waiting");
    assert(
      !(
        "message" in before ||
        "accountId" in before ||
        "sessionToken" in before
      ),
    );
    await assert.rejects(
      f.identity.pairingStatus(p.accepted.code, "fixture-ip"),
    );
    await assert.rejects(f.identity.pairingStatus(id(), "fixture-ip"));
    await assert.rejects(
      f.identity.pairingComplete(
        f.ticket,
        Buffer.alloc(3309).toString("base64"),
        "fixture-ip",
      ),
    );
    const stranger = await f.account("thirdparty");
    await assert.rejects(
      f.identity.pairingReview(stranger.proof, p.accepted.code, id()),
      { code: "cloud_pairing_unavailable" },
    );
    const review = await f.identity.pairingReview(
      f.owner.proof,
      p.accepted.code,
      id(),
    );
    assert.deepEqual(review.device, f.candidate.device);
    assert.equal(review.accountId, f.owner.session.accountId);
    assert.equal(review.address, f.owner.address);
    assert.equal(review.approvingDeviceId, f.owner.device.deviceId);
    assert.equal(review.code, p.accepted.code);
    await assert.rejects(
      f.identity.pairingApprove(
        f.owner.proof,
        p.accepted.code,
        review.challengeId,
        f.sign(stranger.signing, review.message),
      ),
      { code: "cloud_pairing_signature" },
    );
    assert.equal(
      (await f.identity.pairingStatus(f.ticket, "fixture-ip")).state,
      "waiting",
    );
    await f.identity.pairingApprove(
      f.owner.proof,
      p.accepted.code,
      review.challengeId,
      f.sign(f.owner.signing, review.message),
    );
    const approved = await f.identity.pairingStatus(f.ticket, "fixture-ip");
    assert.equal(approved.state, "approved");
    assert(
      !(
        "principal" in approved ||
        "session" in approved ||
        "ticket" in approved
      ),
    );
    assert.equal(
      await f.repository.run((tx) =>
        tx.read(`binding:${f.candidate.device.deviceId}`),
      ),
      null,
    );
    const signature = f.sign(f.candidate.signing, review.message);
    const completed = await f.identity.pairingComplete(
      f.ticket,
      signature,
      "fixture-ip",
    );
    assert.deepEqual(completed, {
      accountId: f.owner.session.accountId,
      deviceId: f.candidate.device.deviceId,
      address: f.owner.address,
    });
    assert(!("sessionToken" in completed));
    assert.deepEqual(
      await f.identity.pairingComplete(f.ticket, signature, "fixture-ip"),
      completed,
      "exact completion retry returns the committed receipt",
    );
    await assert.rejects(
      f.identity.pairingComplete(
        f.ticket,
        f.sign(stranger.signing, review.message),
        "fixture-ip",
      ),
    );
    assert.equal(
      (await f.identity.pairingStatus(f.ticket, "fixture-ip")).state,
      "complete",
    );
    const login = await f.identity.challenge(
      {
        purpose: "login",
        address: f.owner.address,
        deviceId: f.candidate.device.deviceId,
        publicKey: f.candidate.device.publicKey,
        operationId: id(),
      },
      "fixture-ip",
    );
    const session = await f.identity.complete(
      login.challengeId,
      f.sign(
        f.candidate.signing,
        login.message,
        Buffer.from("ogen.cloud.authentication.v1"),
      ),
    );
    assert.equal(session.accountId, completed.accountId);
    assert.notEqual(session.sessionToken, f.owner.session.sessionToken);
    const pending = await f.repository.run((tx) =>
      tx.read(`enrollment:${review.challengeId}`),
    );
    assert.equal(pending!.payload.consumed, true);
    await writeFile(
      path.resolve(
        __dirname,
        "../../../../artifacts/cloud-pairing-protocol-domain.json",
      ),
      JSON.stringify({
        schema: "ogen.cloud.pairing.protocol.v1",
        profile: "domain-real-crypto-sqlite",
        now: 1794760000,
        input: f.input,
        challenge: p.challenge,
        proposed: p.accepted,
        review,
        approved,
        complete: completed,
      }),
      { mode: 0o600 },
    );
  } finally {
    await f.close();
  }
});

test("possession proof has bounded attempts, ticket separation, exact key bindings and challenge expiry", async () => {
  const f = await fixture();
  try {
    await assert.rejects(
      f.identity.pairingChallenge({ ...f.input, deviceId: id() }, "fixture-ip"),
      { code: "cloud_device_key_binding" },
    );
    const challenge = await f.identity.pairingChallenge(f.input, "fixture-ip");
    await assert.rejects(
      f.identity.pairingPropose(
        challenge.challengeId,
        f.sign(f.candidate.signing, challenge.message),
        id(),
        "fixture-ip",
      ),
    );
    for (let attempt = 0; attempt < 3; attempt++) {
      await assert.rejects(
        f.identity.pairingPropose(
          challenge.challengeId,
          Buffer.alloc(3309).toString("base64"),
          f.ticket,
          "fixture-ip",
        ),
        { code: "cloud_pairing_signature" },
      );
    }
    await assert.rejects(
      f.identity.pairingPropose(
        challenge.challengeId,
        f.sign(f.candidate.signing, challenge.message),
        f.ticket,
        "fixture-ip",
      ),
      { code: "cloud_pairing_unavailable" },
    );
    const expiredTicket = id();
    const other = {
      ...f.input,
      operationId: id(),
      ticketHash: digest(Buffer.from(expiredTicket, "hex")),
    };
    const expired = await f.identity.pairingChallenge(other, "fixture-ip");
    f.advance(120);
    await assert.rejects(
      f.identity.pairingPropose(
        expired.challengeId,
        f.sign(f.candidate.signing, expired.message),
        expiredTicket,
        "fixture-ip",
      ),
      { code: "cloud_pairing_unavailable" },
    );
  } finally {
    await f.close();
  }
});

test("a lost proposal reply resumes after proof expiry only with a new matching key proof and never renews its ticket lifetime", async () => {
  const f = await fixture();
  try {
    const first = await f.proposed();
    f.advance(121);
    const challenge = await f.identity.pairingChallenge(f.input, "fixture-ip");
    assert.notEqual(challenge.challengeId, first.challenge.challengeId);
    await assert.rejects(
      f.identity.pairingPropose(
        challenge.challengeId,
        Buffer.alloc(3309).toString("base64"),
        f.ticket,
        "fixture-ip",
      ),
      { code: "cloud_pairing_signature" },
    );
    const signature = f.sign(f.candidate.signing, challenge.message);
    const recovered = await f.identity.pairingPropose(
      challenge.challengeId,
      signature,
      f.ticket,
      "fixture-ip",
    );
    assert.deepEqual(
      recovered,
      first.accepted,
      "recovery retains the original code and absolute deadline",
    );
    assert.deepEqual(
      await f.identity.pairingPropose(
        challenge.challengeId,
        signature,
        f.ticket,
        "fixture-ip",
      ),
      recovered,
    );
    assert.equal(
      (await f.identity.pairingStatus(f.ticket, "fixture-ip")).state,
      "waiting",
      "recovery cannot approve a device",
    );
    f.advance(121);
    const changed = await f.identity.pairingChallenge(
      { ...f.input, label: "Substitution" },
      "fixture-ip",
    );
    await assert.rejects(
      f.identity.pairingPropose(
        changed.challengeId,
        f.sign(f.candidate.signing, changed.message),
        f.ticket,
        "fixture-ip",
      ),
      { code: "cloud_pairing_unavailable" },
    );
    f.advance(358);
    await assert.rejects(f.identity.pairingStatus(f.ticket, "fixture-ip"), {
      code: "cloud_pairing_unavailable",
    });
  } finally {
    await f.close();
  }
});

test("approval expiry and account/device/session revocation cannot survive the final signature verification boundary", async () => {
  for (const boundary of ["expired", "session", "device", "account"] as const) {
    const f = await fixture();
    try {
      const p = await f.approved();
      if (boundary === "expired") f.advance(120);
      else
        f.afterVerification(() =>
          f.repository.run(async (tx) => {
            const key =
              boundary === "session"
                ? `session:${digest(f.owner.session.sessionToken)}`
                : boundary === "device"
                  ? `device:${f.owner.device.deviceId}`
                  : `account:${f.owner.session.accountId}`;
            const row = (await tx.read(key))!;
            await tx.replace(
              {
                ...row,
                revision: row.revision + 1,
                payload: {
                  ...row.payload,
                  ...(boundary === "account"
                    ? { epoch: Number(row.payload.epoch ?? 0) + 1 }
                    : { active: false }),
                },
              },
              row.revision,
            );
          }),
        );
      await assert.rejects(
        f.identity.pairingComplete(f.ticket, p.newSignature, "fixture-ip"),
      );
      assert.equal(
        await f.repository.run((tx) =>
          tx.read(`device:${f.candidate.device.deviceId}`),
        ),
        null,
      );
      assert.equal(
        (await f.repository.run((tx) =>
          tx.read(`enrollment:${p.review.challengeId}`),
        ))!.payload.consumed,
        false,
      );
    } finally {
      await f.close();
    }
  }
});

test("pairing consumption, unique device binding and audit are one rollback-safe transaction", async () => {
  const f = await fixture();
  try {
    const p = await f.approved();
    f.afterVerification(async () => {
      f.repository.failAfter = 4;
    });
    await assert.rejects(
      f.identity.pairingComplete(f.ticket, p.newSignature, "fixture-ip"),
    );
    f.repository.failAfter = null;
    assert.equal(
      (await f.identity.pairingStatus(f.ticket, "fixture-ip")).state,
      "approved",
    );
    assert.equal(
      await f.repository.run((tx) =>
        tx.read(`binding:${f.candidate.device.deviceId}`),
      ),
      null,
    );
    assert.equal(
      await f.repository.run((tx) =>
        tx.read(`device:${f.candidate.device.deviceId}`),
      ),
      null,
    );
    assert.equal(
      (await f.repository.run((tx) =>
        tx.read(`enrollment:${p.review.challengeId}`),
      ))!.payload.consumed,
      false,
    );
    await f.identity.pairingComplete(f.ticket, p.newSignature, "fixture-ip");
    const enrolled = await f.repository.run((tx) =>
      tx.read(`device:${f.candidate.device.deviceId}`),
    );
    assert.equal(enrolled!.payload.approvedBy, f.owner.device.deviceId);
    await assert.rejects(
      f.identity.pairingReview(f.owner.proof, p.accepted.code, id()),
    );
  } finally {
    f.repository.failAfter = null;
    await f.close();
  }
});

test("pairing inherits the device-capacity check and unique binding race from the shared enrollment owner", async () => {
  for (const boundary of ["capacity", "binding"] as const) {
    const f = await fixture();
    try {
      const p = await f.approved();
      f.afterVerification(() =>
        f.repository.run(async (tx) => {
          if (boundary === "capacity") {
            for (let index = 0; index < 63; index++) {
              const deviceId = (index + 100).toString(16).padStart(64, "0");
              await tx.insert({
                key: `device:${deviceId}`,
                kind: "device",
                account: f.owner.session.accountId,
                revision: 1,
                payload: { deviceId, active: true, epoch: 1 },
              });
            }
          } else
            await tx.insert({
              key: `binding:${f.candidate.device.deviceId}`,
              kind: "device-binding",
              account: "f".repeat(64),
              revision: 1,
              payload: { retired: true },
            });
        }),
      );
      await assert.rejects(
        f.identity.pairingComplete(f.ticket, p.newSignature, "fixture-ip"),
      );
      assert.equal(
        (await f.identity.pairingStatus(f.ticket, "fixture-ip")).state,
        "approved",
      );
      assert.equal(
        await f.repository.run((tx) =>
          tx.read(`device:${f.candidate.device.deviceId}`),
        ),
        null,
      );
      assert.equal(
        (await f.repository.run((tx) =>
          tx.read(`enrollment:${p.review.challengeId}`),
        ))!.payload.consumed,
        false,
      );
    } finally {
      await f.close();
    }
  }
});

test("the original profile attests one immutable receiving key, current epoch and usage, with one audit fact", async () => {
  const f = await fixture();
  try {
    const operation = id(),
      receivingPublic = f.owner.device.receivingPublic;
    const transcript = (overrides: object = {}) => ({
      schema: "ogen.device.receiver.v1",
      audience,
      accountId: f.owner.session.accountId,
      deviceId: f.owner.device.deviceId,
      deviceEpoch: 1,
      operationId: operation,
      receivingPublicDigest: digest(Buffer.from(receivingPublic, "base64")),
      receivingKeyVersion: 1,
      usage: "portfolio.receive",
      ...overrides,
    });
    const encoded = (value: object) =>
      Buffer.from("OGEN-CLOUD-RECEIVER-1\n" + stable(value)).toString("base64");
    const message = encoded(transcript()),
      signature = f.sign(f.owner.signing, message);
    const before = (await f.repository.run((tx) =>
      tx.read(`account:${f.owner.session.accountId}`),
    ))!;
    const receipt = await f.identity.bindReceiving(
      f.owner.proof,
      operation,
      receivingPublic,
      1,
      message,
      signature,
    );
    assert.deepEqual(receipt, {
      deviceId: f.owner.device.deviceId,
      deviceEpoch: 1,
      receivingPublicDigest: transcript().receivingPublicDigest,
      receivingKeyVersion: 1,
    });
    assert.deepEqual(
      await f.identity.bindReceiving(
        f.owner.proof,
        operation,
        receivingPublic,
        1,
        message,
        signature,
      ),
      receipt,
    );
    const nextOperation = id(),
      repeated = encoded(transcript({ operationId: nextOperation }));
    await f.identity.bindReceiving(
      f.owner.proof,
      nextOperation,
      receivingPublic,
      1,
      repeated,
      f.sign(f.owner.signing, repeated),
    );
    const key = `device:${f.owner.device.deviceId}`;
    const row = (await f.repository.run((tx) => tx.read(key)))!;
    assert.deepEqual(
      row.payload.receivingProof,
      { message, signature },
      "retries never replace the original current-epoch proof",
    );
    const account = (await f.repository.run((tx) =>
      tx.read(`account:${f.owner.session.accountId}`),
    ))!;
    assert.equal(
      Number(account.payload.identitySequence),
      Number(before.payload.identitySequence ?? 0) + 1,
    );
    for (const changes of [
      { accountId: id() },
      { deviceId: id() },
      { deviceEpoch: 2 },
      { usage: "push.receive" },
      { receivingPublicDigest: id() },
    ]) {
      const bad = encoded(transcript(changes));
      await assert.rejects(
        f.identity.bindReceiving(
          f.owner.proof,
          operation,
          receivingPublic,
          1,
          bad,
          f.sign(f.owner.signing, bad),
        ),
        { code: "cloud_receiver_binding" },
      );
    }
    await assert.rejects(
      f.identity.bindReceiving(
        f.owner.proof,
        operation,
        receivingPublic,
        1,
        message,
        Buffer.alloc(3309).toString("base64"),
      ),
      { code: "cloud_receiver_signature" },
    );
    const otherPublic = f.candidate.device.receivingPublic;
    const rotating = encoded(
      transcript({
        receivingPublicDigest: digest(Buffer.from(otherPublic, "base64")),
      }),
    );
    await assert.rejects(
      f.identity.bindReceiving(
        f.owner.proof,
        operation,
        otherPublic,
        1,
        rotating,
        f.sign(f.owner.signing, rotating),
      ),
      { code: "cloud_receiver_immutable" },
    );
    const page = await f.identity.deviceKeys(
      f.owner.proof,
      undefined,
      f.owner.device.deviceId,
    );
    assert.deepEqual(page.items[0]!.receivingProof, { message, signature });
  } finally {
    await f.close();
  }
});

test("a receiver attestation cannot commit after device revocation during signature verification", async () => {
  const f = await fixture();
  try {
    const operation = id(),
      receivingPublic = f.owner.device.receivingPublic;
    const message = Buffer.from(
      "OGEN-CLOUD-RECEIVER-1\n" +
        stable({
          schema: "ogen.device.receiver.v1",
          audience,
          accountId: f.owner.session.accountId,
          deviceId: f.owner.device.deviceId,
          deviceEpoch: 1,
          operationId: operation,
          receivingPublicDigest: digest(Buffer.from(receivingPublic, "base64")),
          receivingKeyVersion: 1,
          usage: "portfolio.receive",
        }),
    ).toString("base64");
    f.afterVerification(() =>
      f.repository.run(async (tx) => {
        const row = (await tx.read(`device:${f.owner.device.deviceId}`))!;
        await tx.replace(
          {
            ...row,
            revision: row.revision + 1,
            payload: { ...row.payload, active: false, epoch: 2 },
          },
          row.revision,
        );
      }),
    );
    await assert.rejects(
      f.identity.bindReceiving(
        f.owner.proof,
        operation,
        receivingPublic,
        1,
        message,
        f.sign(f.owner.signing, message),
      ),
      { code: "cloud_session_revoked" },
    );
    const row = (await f.repository.run((tx) =>
      tx.read(`device:${f.owner.device.deviceId}`),
    ))!;
    assert.equal(row.payload.receivingProof, undefined);
    assert.equal(row.payload.receivingPublic, undefined);
  } finally {
    await f.close();
  }
});
