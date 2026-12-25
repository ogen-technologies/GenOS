// Executed by the existing disposable Gen.init + Mongo replica set + Redis
// harness. All user and interservice requests traverse native HTTP middleware.
const assert = require("node:assert/strict"),
  crypto = require("node:crypto"),
  path = require("node:path");
module.exports = async ({
  root,
  api,
  vault,
  cypher,
  signing,
  publicKey,
  deviceId,
  token,
  accountId,
  hidden,
  receivingPublic,
  base,
  storeSecurity,
}) => {
  const id = () => crypto.randomBytes(32).toString("hex"),
    digest = (bytes) =>
      crypto.createHash("sha3-256").update(bytes).digest("hex"),
    audience = process.env.CLOUD_STORE_PUBLIC_URL;
  const material = vault.generate(cypher.MaterialUsage.MlDsa65Private),
    publisherPublic = Buffer.from(
      vault.publicKey(material, cypher.MaterialUsage.MlDsa65Private),
    ).toString("base64"),
    publisher = digest(Buffer.from(publisherPublic, "base64")),
    keyId = id();
  const { portableFixture } = require(
    path.join(root, "dist/tests/support/portable.js"),
  );
  const portable = portableFixture(
    { vault, crypto: cypher, material: signing, publicKey },
    accountId,
    keyId,
    [{ id: deviceId, publicKey: receivingPublic }],
    { material },
  );
  const page = await api("/wallet/keys", undefined, token);
  const created = await api(
    "/wallet/portable",
    {
      operationId: id(),
      expectedRevision: page.value.revision,
      mode: "create",
      envelope: portable.encoded,
      label: "Native publisher",
      notBefore: 0,
      expiresAt: 0,
      receivingPublic,
    },
    token,
  );
  assert.equal(created.response.status, 200);
  const request = {
    keyId,
    keyVersion: 1,
    publicKey: publisherPublic,
    label: "Native publisher",
    operationId: id(),
  };
  assert.equal(
    (await api("/publishing/key/challenge", request)).response.status,
    401,
  );
  const challenge = await api("/publishing/key/challenge", request, token);
  assert.equal(challenge.response.status, 200);
  const signature = Buffer.from(
    vault.sign(
      material,
      Buffer.from(challenge.value.message, "base64"),
      Buffer.from("ogen.store.publisher.proof.v1"),
    ),
  ).toString("base64");
  const proved = await api(
    "/publishing/key/complete",
    { challengeId: challenge.value.challengeId, signature },
    token,
  );
  assert.equal(proved.response.status, 200);
  assert.equal(proved.value.publisher, publisher);
  assert.notEqual(
    (
      await api(
        "/publishing/key/complete",
        { challengeId: challenge.value.challengeId, signature },
        token,
      )
    ).response.status,
    200,
  );
  const grantToken = id();
  hidden.push(grantToken);
  const issued = await api(
    "/publishing/grant",
    {
      token: grantToken,
      publisher,
      keyVersion: 1,
      expiresAt: Math.floor(Date.now() / 1000) + 300,
      operations: ["enroll", "stage", "reconcile"],
    },
    token,
  );
  assert.equal(issued.response.status, 200);
  assert.equal(issued.value.account, accountId);
  assert.equal(issued.value.audience, audience);
  const {
    buildSignedHeaders,
  } = require("@ogen-technologies/gen-node/microservices");
  async function signed(route, body, previousHeaders) {
    const headers =
      previousHeaders ??
      buildSignedHeaders({
        method: "POST",
        path: route,
        body,
        serviceName: "ogen-store",
        targetService: "ogen-cloud",
        security: storeSecurity,
        envelopeVersion: 2,
      });
    const response = await fetch(base + route, {
      method: "POST",
      headers: { ...headers, "content-type": "application/json" },
      body: JSON.stringify(body),
    });
    const value = await response.json();
    return { response, value: value.data ?? value, headers };
  }
  const lookup = { token: grantToken, audience };
  assert.notEqual(
    (await api("/publishing/introspect", lookup, grantToken)).response.status,
    200,
  );
  const resolved = await signed("/publishing/introspect", lookup);
  assert.equal(resolved.response.status, 200);
  assert.equal(resolved.value.publisher, publisher);
  assert.notEqual(
    (await signed("/publishing/introspect", lookup, resolved.headers)).response
      .status,
    200,
  );
  assert.notEqual(
    (
      await signed("/publishing/introspect", {
        ...lookup,
        audience: "https://foreign.ogen.test",
      })
    ).response.status,
    200,
  );
  const operation = {
    ...lookup,
    operationId: id(),
    operation: "stage",
    digest: id(),
  };
  const admitted = await signed("/publishing/admit", operation);
  assert.equal(admitted.response.status, 200);
  assert.equal(admitted.value.digest, operation.digest);
  assert.equal(admitted.value.expiresAt - admitted.value.admittedAt, 15);
  const repeated = await signed("/publishing/admit", operation);
  assert.equal(repeated.response.status, 200);
  assert.equal(repeated.value.permitId, admitted.value.permitId);
  assert.notEqual(
    (await signed("/publishing/admit", { ...operation, digest: id() })).response
      .status,
    200,
  );
  assert.notEqual(
    (
      await signed("/publishing/admit", {
        ...operation,
        operationId: id(),
        operation: "submit",
      })
    ).response.status,
    200,
  );
  const revoked = await api(
    "/publishing/revoke",
    { grantId: issued.value.grantId, epoch: 1 },
    token,
  );
  assert.equal(revoked.response.status, 200);
  assert.equal(revoked.value.epoch, 2);
  assert.notEqual(
    (await signed("/publishing/admit", operation)).response.status,
    200,
  );
  const listed = await api("/publishing/grants", {}, token);
  assert.equal(listed.response.status, 200);
  assert(!JSON.stringify(listed.value).includes(grantToken));
  return {
    passed: true,
    checks: [
      "native-user-bearer",
      "real-portable-publisher-key",
      "domain-bound-key-proof",
      "proof-single-use",
      "native-signed-store-envelope-v2",
      "redis-transport-replay-denied",
      "exact-audience-and-scope",
      "exact-operation-receipt",
      "changed-operation-denied",
      "grant-revocation-denies-existing-permit",
      "no-bearer-in-listing",
    ],
  };
};
