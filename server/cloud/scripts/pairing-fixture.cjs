// Invoked by the real Gen.init/Mongo/Redis HTTP fixture. No auth/driver shortcut.
const assert = require("node:assert/strict"),
  crypto = require("node:crypto"),
  fs = require("node:fs"),
  path = require("node:path");
module.exports = async ({
  root,
  api,
  vault,
  cypher,
  signing,
  publicKey,
  deviceId,
  address,
  token,
  accountId,
  hidden,
  receivingPublic: ownedReceivingPublic,
  deviceEpoch,
  audience,
}) => {
  const id = () => crypto.randomBytes(32).toString("hex"),
    digest = (bytes) =>
      crypto.createHash("sha3-256").update(bytes).digest("hex"),
    context = Buffer.from("ogen.cloud.device.approval.v2"),
    sign = (key, message, domain = context) =>
      Buffer.from(
        vault.sign(key, Buffer.from(message, "base64"), domain),
      ).toString("base64");
  const { stable } = require(
    path.join(root, "dist/src/services/validation.js"),
  );
  assert(
    Number.isSafeInteger(deviceEpoch) && deviceEpoch > 0,
    "session echoes its actual device epoch",
  );
  assert.equal(Buffer.from(ownedReceivingPublic, "base64").length, 1184);
  const receivingOperation = id();
  const receiverTranscript = (overrides = {}) => ({
    schema: "ogen.device.receiver.v1",
    audience,
    accountId,
    deviceId,
    deviceEpoch,
    operationId: receivingOperation,
    receivingPublicDigest: digest(Buffer.from(ownedReceivingPublic, "base64")),
    receivingKeyVersion: 1,
    usage: "portfolio.receive",
    ...overrides,
  });
  const receiverMessage = (overrides = {}) =>
    Buffer.from(
      "OGEN-CLOUD-RECEIVER-1\n" + stable(receiverTranscript(overrides)),
    ).toString("base64");
  const message = receiverMessage();
  const bindBody = {
    operationId: receivingOperation,
    receivingPublic: ownedReceivingPublic,
    keyVersion: 1,
    proofMessage: message,
    proofSignature: sign(signing, message),
  };
  assert.equal(
    (await api("/identity/receiving", bindBody)).response.status,
    401,
  );
  const bound = await api("/identity/receiving", bindBody, token);
  assert.equal(bound.response.status, 200);
  assert.deepEqual(bound.value, {
    deviceId,
    deviceEpoch,
    receivingPublicDigest: receiverTranscript().receivingPublicDigest,
    receivingKeyVersion: 1,
  });
  assert.equal(
    (await api("/identity/receiving", bindBody, token)).response.status,
    200,
  );
  const substitution = receiverMessage({ usage: "push.receive" });
  assert.equal(
    (
      await api(
        "/identity/receiving",
        {
          ...bindBody,
          proofMessage: substitution,
          proofSignature: sign(signing, substitution),
        },
        token,
      )
    ).response.status,
    403,
  );
  const keyPage = await api("/identity/devices/keys", { deviceId }, token);
  assert.equal(keyPage.response.status, 200);
  assert.equal(keyPage.value.items.length, 1);
  assert.deepEqual(keyPage.value.items[0].receivingProof, {
    message,
    signature: bindBody.proofSignature,
  });
  const audit = await api("/identity/audit", { limit: 32 }, token);
  assert.equal(audit.response.status, 200);
  assert.equal(
    audit.value.items.filter(
      (entry) =>
        entry.event === "device.receiving-attested" &&
        entry.deviceId === deviceId,
    ).length,
    1,
  );
  const newcomer = vault.generate(cypher.MaterialUsage.MlDsa65Private),
    receiving = vault.generate(cypher.MaterialUsage.MlKem768Private),
    nextPublic = Buffer.from(
      vault.publicKey(newcomer, cypher.MaterialUsage.MlDsa65Private),
    ).toString("base64"),
    receivingPublic = Buffer.from(
      vault.publicKey(receiving, cypher.MaterialUsage.MlKem768Private),
    ).toString("base64"),
    nextId = digest(Buffer.from(nextPublic, "base64")),
    ticket = id();
  hidden.push(ticket);
  const input = {
    address,
    operationId: id(),
    ticketHash: digest(Buffer.from(ticket, "hex")),
    deviceId: nextId,
    publicKey: nextPublic,
    receivingPublic,
    label: "Native pairing PC",
  };
  assert.equal(
    (await api("/identity/pairing/challenge", input, undefined, false)).response
      .status,
    403,
  );
  assert.equal(
    (
      await api(
        "/identity/pairing/challenge",
        input,
        undefined,
        true,
        "https://foreign.ogen.test",
      )
    ).response.status,
    403,
  );
  const challenge = await api("/identity/pairing/challenge", input);
  assert.equal(challenge.response.status, 200);
  const proof = {
    challengeId: challenge.value.challengeId,
    signature: sign(newcomer, challenge.value.message),
    ticket,
  };
  const proposed = await api("/identity/pairing/propose", proof);
  assert.equal(proposed.response.status, 200);
  assert.match(proposed.value.code, /^[a-f0-9]{32}$/);
  const code = proposed.value.code,
    operationId = id();
  assert.equal(
    (await api("/identity/pairing/review", { code, operationId })).response
      .status,
    401,
  );
  assert.equal(
    (await api("/identity/pairing/status", { ticket: id() })).response.status,
    403,
  );
  const pending = await api("/identity/pairing/status", { ticket });
  assert.equal(pending.response.status, 200);
  assert.equal(pending.value.state, "waiting");
  const replay = await api("/identity/pairing/propose", proof);
  assert.equal(replay.response.status, 200);
  assert.deepEqual(replay.value, proposed.value);
  const review = await api(
    "/identity/pairing/review",
    { code, operationId },
    token,
  );
  assert.equal(review.response.status, 200);
  assert.equal(review.value.accountId, accountId);
  assert.equal(review.value.address, address);
  assert.equal(review.value.approvingDeviceId, deviceId);
  assert.equal(review.value.approvingPublic, publicKey);
  assert.deepEqual(review.value.device, {
    deviceId: nextId,
    publicKey: nextPublic,
    receivingPublic,
    label: input.label,
  });
  assert.equal(
    (await api("/identity/pairing/status", { ticket })).value.state,
    "waiting",
    "review alone authorizes nothing",
  );
  const approval = {
    code,
    challengeId: review.value.challengeId,
    signature: sign(signing, review.value.message),
  };
  assert.equal(
    (await api("/identity/pairing/approve", approval, token)).response.status,
    200,
  );
  const approved = await api("/identity/pairing/status", { ticket });
  assert.equal(approved.response.status, 200);
  assert.equal(approved.value.state, "approved");
  assert.equal(approved.value.message, review.value.message);
  assert.equal(approved.value.approvalSignature, approval.signature);
  assert(
    !(
      "sessionToken" in approved.value ||
      "principal" in approved.value ||
      "ticket" in approved.value
    ),
  );
  assert(Buffer.byteLength(JSON.stringify(approved.value)) <= 16384);
  const completion = {
      ticket,
      newSignature: sign(newcomer, review.value.message),
    },
    complete = await api("/identity/pairing/complete", completion);
  assert.equal(complete.response.status, 200);
  assert.deepEqual(complete.value, { accountId, deviceId: nextId, address });
  assert(!("sessionToken" in complete.value));
  const resumed = await api("/identity/pairing/complete", completion);
  assert.equal(resumed.response.status, 200);
  assert.deepEqual(resumed.value, complete.value);
  const login = await api("/identity/challenge", {
    purpose: "login",
    address,
    deviceId: nextId,
    publicKey: nextPublic,
    operationId: id(),
  });
  assert.equal(login.response.status, 200);
  const session = await api("/identity/complete", {
    challengeId: login.value.challengeId,
    signature: sign(
      newcomer,
      login.value.message,
      Buffer.from("ogen.cloud.authentication.v1"),
    ),
  });
  assert.equal(session.response.status, 200);
  assert.equal(session.value.accountId, accountId);
  assert.notEqual(session.value.sessionToken, token);
  hidden.push(session.value.sessionToken);
  const devices = await api("/identity/devices", undefined, token),
    enrolled = devices.value.find((d) => d.deviceId === nextId);
  assert.equal(enrolled.active, true);
  assert.equal(
    (
      await api(
        "/identity/revoke",
        { deviceId: nextId, expectedEpoch: enrolled.epoch },
        token,
      )
    ).response.status,
    200,
  );
  assert.equal(
    (await api("/identity/pairing/status", { ticket })).response.status,
    403,
  );
  assert.equal(
    (await api("/identity/devices", undefined, session.value.sessionToken))
      .response.status,
    401,
  );
  const protocolFile = path.resolve(
    root,
    "../../artifacts/cloud-pairing-protocol.json",
  );
  // Only public keys, signatures and dummy fixture identities; no ticket,
  // private key, session bearer or database/Redis credentials are exported.
  fs.writeFileSync(
    protocolFile,
    JSON.stringify({
      schema: "ogen.cloud.pairing.protocol.v1",
      input,
      challenge: challenge.value,
      proposed: proposed.value,
      review: review.value,
      approved: approved.value,
      complete: complete.value,
      receiverBinding: keyPage.value.items[0],
    }),
    { mode: 0o600 },
  );
  return {
    passed: true,
    productionAdmission: false,
    checks: [
      "native-origin-xapp",
      "current-epoch-receiver-attestation",
      "proposal-key-proof",
      "public-code-not-authority",
      "target-account-bound",
      "explicit-review-and-approval",
      "both-device-signatures",
      "atomic-completion-receipt",
      "fresh-device-login",
      "revocation-denies-receipt-and-session",
    ],
    protocolFile,
  };
};
