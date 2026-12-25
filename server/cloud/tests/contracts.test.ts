import test from "node:test";
import assert from "node:assert/strict";
import Gen, {
  enforceRouteContract,
  type TController,
} from "@ogen-technologies/gen-node";
import RoutersFactory from "@ogen-technologies/gen-node/routers.factory";
import { getModelDefinition } from "@ogen-technologies/gen-node/model";
import "../src/core/identity/_controllers/identity.ctrl";
import "../src/core/identity/_controllers/lifecycle.ctrl";
import "../src/core/identity/_controllers/pairing.ctrl";
import "../src/core/identity/_controllers/receiving.ctrl";
import "../src/core/wallet/_controllers/wallet.ctrl";
import "../src/core/wallet/_controllers/history.ctrl";
import model from "../src/services/persistence/model";
import { routeAuthority } from "../src/services/authority";
const controllers = Gen.controllers as TController[];
const find = (id: string) => {
  const found = controllers.find((c) => c.route.contract?.operationId === id);
  assert(found, id);
  return found;
};
test("every cloud route has an explicit contract; device sessions are verified instead of accepting a bearer string or Admin mirror", async () => {
  const routes = controllers.filter(
    (c) =>
      c.route.contract?.operationId?.startsWith("cloud.identity.") ||
      c.route.contract?.operationId?.startsWith("cloud.wallet."),
  );
  assert.equal(routes.length, 36);
  for (const c of routes) {
    assert.equal(c.route.contract!.exposure, "public");
    if (
      ![
        "cloud.identity.challenge",
        "cloud.identity.complete",
        "cloud.identity.recovery.challenge",
        "cloud.identity.recovery.complete",
        "cloud.identity.pairing.challenge",
        "cloud.identity.pairing.propose",
        "cloud.identity.pairing.status",
        "cloud.identity.pairing.complete",
      ].includes(c.route.contract!.operationId!)
    ) {
      assert.equal(c.route.contract!.auth, "bearer");
      assert.equal(typeof c.route.contract!.verifyBearer, "function");
      await assert.rejects(
        enforceRouteContract({
          gen: {
            identity: { service: { verifyBearer: async () => false } },
          } as unknown as typeof Gen.node,
          controller: c,
          request: {
            headers: { authorization: "Bearer " + "1".repeat(64) },
            adminActorUserUid: "forged",
            accountId: "forged",
            query: {},
            body: {},
            params: {},
          },
        }),
      );
    }
  }
  assert.throws(() =>
    routeAuthority({ accountId: "forged", adminActorUserUid: "forged" }),
  );
});
test("challenge schemas reject injection, unknown input and oversized public keys before service access", async () => {
  const c = find("cloud.identity.challenge");
  const valid = {
    purpose: "register",
    address: "test@ogen-technologies.com",
    deviceId: "1".repeat(64),
    operationId: "2".repeat(64),
    publicKey: Buffer.alloc(1952).toString("base64"),
  };
  await enforceRouteContract({
    gen: Gen.node,
    controller: c,
    request: { headers: {}, body: valid, query: {}, params: {} },
  });
  for (const body of [
    { ...valid, administrator: true },
    { ...valid, deviceId: { $gt: "" } },
    { ...valid, publicKey: valid.publicKey + "AAAA" },
  ])
    await assert.rejects(
      enforceRouteContract({
        gen: Gen.node,
        controller: c,
        request: { headers: {}, body, query: {}, params: {} },
      }),
    );
});
test("pairing schemas bind full public-key sizes and a private ticket, never caller-supplied account authority", async () => {
  const controller = find("cloud.identity.pairing.challenge");
  const valid = {
    operationId: "1".repeat(64),
    ticketHash: "2".repeat(64),
    deviceId: "3".repeat(64),
    address: "pairing@ogen-technologies.com",
    label: "Nouveau PC",
    publicKey: Buffer.alloc(1952).toString("base64"),
    receivingPublic: Buffer.alloc(1184).toString("base64"),
  };
  await enforceRouteContract({
    gen: Gen.node,
    controller,
    request: { headers: {}, body: valid, query: {}, params: {} },
  });
  for (const body of [
    { ...valid, accountId: "f".repeat(64) },
    { ...valid, ticketHash: "a".repeat(32) },
    { ...valid, receivingPublic: valid.receivingPublic + "AAAA" },
    { ...valid, label: "x".repeat(65) },
  ]) {
    await assert.rejects(
      enforceRouteContract({
        gen: Gen.node,
        controller,
        request: { headers: {}, body, query: {}, params: {} },
      }),
    );
  }
  await assert.rejects(
    enforceRouteContract({
      gen: Gen.node,
      controller: find("cloud.identity.pairing.status"),
      request: {
        headers: {},
        body: { code: "a".repeat(32) },
        query: {},
        params: {},
      },
    }),
  );
});
test("gen-node response envelope matches the Rust client contract and cloud collection is not exposed in Admin", () => {
  assert.deepEqual(
    RoutersFactory.createResponse(
      { revision: 1 },
      { hideRouterResponseTime: true } as never,
      5,
    ),
    { code: 200, data: { revision: 1 } },
  );
  const declaration = getModelDefinition(model)!;
  assert.equal(declaration.collection, "cloud_records_v1");
  assert.deepEqual(declaration.admin, { read: false, write: false });
  assert.equal(declaration.fields.key!.unique, true);
  assert(
    declaration.indexes!.some(
      (i) => i.expireAfterSeconds === 0 && i.fields[0] === "expiresAt",
    ),
  );
});

test("actual published Mongo schema validates the system scope and refuses empty account strings without a live database", async () => {
  const { DatabaseCore, DatabaseMongoDB } =
    await import("@ogen-technologies/gen-node/databases");
  type RequiredPath = {
    doValidate(value: unknown, scope: unknown, options: unknown): Promise<void>;
  };
  let schema: { path(name: string): RequiredPath } | undefined;
  const connection = {
    model: (_name: string, value: unknown) => {
      schema = value as typeof schema;
      return { schema: value };
    },
  };
  const database = new DatabaseMongoDB({
    name: "cloud-schema-test",
    type: Gen.DATABASE_TYPES.MONGODB,
    host: "127.0.0.1",
    port: "27017",
    database: "unused",
  });
  // Use the public base contract with an inert model sink: no network is opened.
  DatabaseCore.prototype.connect.call(database, connection);
  database.createModel("CloudSchemaContract", model as never);
  assert(schema);
  const validate = (value: unknown) =>
    schema!.path("account").doValidate(value, {}, {});
  await assert.rejects(validate(""));
  await validate("system");
  await validate("1".repeat(64));
});
