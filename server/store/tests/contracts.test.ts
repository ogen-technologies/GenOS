import { test } from "node:test";
import assert from "node:assert/strict";
import Gen, {
  enforceRouteContract,
  type TController,
} from "@ogen-technologies/gen-node";
import "../src/core/catalog/_controllers/catalog.ctrl";
import "../src/core/publishers/_controllers/publishers.ctrl";
import { PublisherEntity } from "../src/core/publishers/publishers.entity";
import {
  routeAuthority,
  requireAuthority,
  type Authority,
} from "../src/services/authority";

test("publication and publisher approval demand authenticated Admin capabilities; catalogue permits guests", async () => {
  const controllers = Gen.controllers as TController[];
  const publish = controllers.find(
    (c) => c.route.contract?.operationId === "store.release.publish",
  )!;
  const approve = controllers.find(
    (c) => c.route.contract?.operationId === "store.publishers.approve",
  )!;
  const catalogue = controllers.find(
    (c) => c.route.contract?.operationId === "store.catalogue.list",
  )!;
  assert(publish && approve && catalogue);
  assert.equal(publish.route.contract?.auth, "admin");
  assert.deepEqual(publish.route.contract?.capabilities, [
    "store.releases.publish",
  ]);
  assert.equal(approve.route.contract?.auth, "admin");
  assert.deepEqual(approve.route.contract?.capabilities, [
    "store.publishers.manage",
  ]);
  await assert.rejects(
    enforceRouteContract({
      gen: Gen.node,
      controller: publish,
      request: {
        headers: {},
        body: { package: "A".repeat(16) },
        query: {},
        params: {},
      },
    }),
  );
  await assert.rejects(
    enforceRouteContract({
      gen: Gen.node,
      controller: approve,
      request: {
        headers: { authorization: "Bearer forged" },
        adminActorUserUid: "forged",
        body: { publicKey: "A".repeat(2604), label: "Fake" },
        query: {},
        params: {},
      },
    }),
  );
  await enforceRouteContract({
    gen: Gen.node,
    controller: catalogue,
    request: { headers: {}, query: {}, params: {} },
  });
  await assert.rejects(
    enforceRouteContract({
      gen: Gen.node,
      controller: catalogue,
      request: { headers: {}, query: { after: { $gt: "" } }, params: {} },
    }),
  );
});
test("publisher identity rejects malformed keys and invisible labels", () => {
  assert.throws(() => PublisherEntity.validate("AAAA", "test"));
  assert.throws(() =>
    PublisherEntity.validate(
      Buffer.alloc(1952).toString("base64"),
      "hidden\u202e",
    ),
  );
});
test("domain write proofs cannot be reconstructed from a user id or serialized RPC input", () => {
  assert.throws(() =>
    routeAuthority({ adminActorUserUid: "forged" }, "publishers"),
  );
  assert.throws(() =>
    requireAuthority(
      { actor: "forged", permission: "publishers" } as unknown as Authority,
      "publishers",
    ),
  );
  assert.throws(() =>
    requireAuthority("forged" as unknown as Authority, "releases"),
  );
});

import { CatalogueService } from "../src/core/catalog/catalog.service";
import { CatalogueRepository } from "../src/core/catalog/catalog.repository";

test("catalogue projection strips action schemas and caps UTF-8 responses with a resumable cursor", async () => {
  let pipeline: Record<string, unknown>[] = [];
  const records = Array.from({ length: 24 }, (_, i) => ({
    id: (i + 1).toString(16).padStart(64, "0"),
    publisher: "p",
    manifest: { description: "é".repeat(2000), abi: 4 },
  }));
  const core = {
    repository: {
      native: {
        aggregate: async (steps: Record<string, unknown>[]) => {
          pipeline = steps;
          return records;
        },
      },
    },
  };
  const service = new CatalogueService(
    core as unknown as ConstructorParameters<typeof CatalogueService>[0],
    () =>
      ({ authorize: async () => {} }) as unknown as ReturnType<
        ConstructorParameters<typeof CatalogueService>[1]
      >,
  );
  const page = await service.list();
  assert(Buffer.byteLength(JSON.stringify(page)) <= 65536);
  assert(page.items.length > 0 && page.items.length < 24);
  assert.equal(page.next, page.items.at(-1)!.id);
  assert.deepEqual(pipeline.at(-1), {
    $project: { "manifest.integration.actions": 0 },
  });
  const repository = new CatalogueRepository(
    core.repository as unknown as ConstructorParameters<
      typeof CatalogueRepository
    >[0],
  );
  await assert.rejects(repository.page("", 33));
  await assert.rejects(repository.page("forged", 24));
});
