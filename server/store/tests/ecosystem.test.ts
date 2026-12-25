import { test, mock } from "node:test";
import assert from "node:assert/strict";
import Gen, {
  enforceRouteContract,
  type TController,
} from "@ogen-technologies/gen-node";
import "../src/core/catalog/_controllers/catalog.ctrl";
import { CatalogueService } from "../src/core/catalog/catalog.service";
import { CatalogueRepository } from "../src/core/catalog/catalog.repository";
import { deriveCompatibility, target } from "../src/core/catalog/compatibility";
import {
  parseManifest,
  type VerifiedRelease,
} from "../src/core/catalog/package";
import { StoreError } from "../src/services/errors";
import * as authorities from "../src/services/authority";
import type { Authority } from "../src/services/authority";

const hex = (n: number) => n.toString(16).padStart(64, "0");
const verified = (version = "1", artifact = hex(2)): VerifiedRelease => ({
  id: hex(1),
  publisher: hex(3),
  artifact,
  bytes: 64,
  publicKey: "fixture",
  manifest: {
    bundle: "org.ogen.example",
    name: "Example",
    description: "Fixture",
    version,
    abi: 4,
    permissions: 0,
    dataSchema: 1,
    iconColor: 0,
    fields: [],
  },
});

test("canonical signed manifest permissions include telephony/notifications and reject undefined bits", () => {
  const integer = (n: number) =>
    n < 24
      ? Buffer.from([n])
      : n <= 255
        ? Buffer.from([24, n])
        : Buffer.from([
            26,
            n >>> 24,
            (n >>> 16) & 255,
            (n >>> 8) & 255,
            n & 255,
          ]);
  const text = (s: string) =>
    Buffer.concat([Buffer.from([0x60 + s.length]), Buffer.from(s)]);
  const encode = (permissions: number) =>
    Buffer.concat([
      Buffer.from([0xaa]),
      integer(0),
      text("org.test.app"),
      integer(1),
      text("App"),
      integer(2),
      text("Fixture"),
      integer(3),
      integer(1),
      integer(4),
      integer(2),
      integer(5),
      integer(permissions),
      integer(6),
      integer(1),
      integer(7),
      integer(0),
      integer(8),
      Buffer.from([0x80]),
      integer(9),
      integer(1),
    ]);
  assert.equal(parseManifest(encode(0x3fffff)).permissions, 0x3fffff);
  assert.throws(() => parseManifest(encode(0x400000)));
});

test("all lifecycle writes enforce dedicated Admin capability contracts and domain proofs", async () => {
  for (const [id, cap] of [
    ["candidate", "stage"],
    ["stage", "stage"],
    ["publish-draft", "publish"],
    ["withdraw", "withdraw"],
  ]) {
    const controller = (Gen.controllers as TController[]).find(
      (c) => c.route.contract?.operationId === `store.release.${id}`,
    )!;
    assert(controller);
    assert.equal(controller.route.contract?.auth, "admin");
    assert.deepEqual(controller.route.contract?.capabilities, [
      `store.releases.${cap}`,
    ]);
    await assert.rejects(
      enforceRouteContract({
        gen: Gen.node,
        controller,
        request: {
          headers: { authorization: "Bearer forged" },
          params: {},
          query: {},
          body: { artifact: hex(2), package: "A".repeat(16) },
          adminActorUserUid: "forged",
        },
      }),
    );
  }
  const service = new CatalogueService(
    { repository: {} } as never,
    () => ({}) as never,
  );
  await assert.rejects(service.stage("YQ==", {} as Authority));
  await assert.rejects(service.candidate(hex(2), {} as Authority));
  await assert.rejects(service.publishDraft(hex(2), {} as Authority));
  await assert.rejects(service.withdraw(hex(2), {} as Authority));
});

test("catalogue derives target compatibility, rejects malformed selectors and omits unsupported architecture", async () => {
  const release = verified();
  const rows = [{ ...release, name: release.manifest.name }];
  let pipeline: Record<string, unknown>[] = [];
  const core = {
    repository: {
      native: {
        aggregate: async (p: Record<string, unknown>[]) => {
          pipeline = p;
          return rows;
        },
      },
    },
  };
  const service = new CatalogueService(
    core as never,
    () => ({ authorize: async () => {} }) as never,
  );
  const compact = await service.list();
  const desktop = await service.list("", 24, target({ surface: "windowed" }));
  assert.equal(compact.items.length, 1);
  assert.deepEqual(compact.items, desktop.items);
  assert.deepEqual(
    compact.items[0]!.compatibility,
    deriveCompatibility(release.manifest),
  );
  assert.equal(
    (await service.list("", 24, target({ architecture: "x86_64" }))).items
      .length,
    0,
  );
  assert.equal(
    (await service.list("", 24, target({ sceneAbi: 2 }))).items.length,
    0,
  );
  assert.throws(() => target({ architecture: "arm32" } as never));
  assert.throws(() => target({ sceneAbi: 7 } as never));
  assert.deepEqual(pipeline[0], {
    $match: { id: { $gt: "" }, state: { $ne: "draft" } },
  });
  assert.deepEqual(pipeline[4], { $match: { state: { $ne: "withdrawn" } } });
  const controller = (Gen.controllers as TController[]).find(
    (c) => c.route.contract?.operationId === "store.catalogue.list",
  )!;
  await enforceRouteContract({
    gen: Gen.node,
    controller,
    request: {
      headers: {},
      params: {},
      query: { architecture: "aarch64", sceneAbi: "4", surface: "windowed" },
    },
  });
  await assert.rejects(
    enforceRouteContract({
      gen: Gen.node,
      controller,
      request: {
        headers: {},
        params: {},
        query: { architecture: "x86_64", sceneAbi: "7" },
      },
    }),
  );
});

function fixture() {
  const rows = new Map<string, Record<string, unknown>>();
  const objects = new Map<string, Buffer>();
  let current = verified();
  let approved = true;
  const data = {
    findOne: async (filter: Record<string, unknown>) =>
      structuredClone(
        [...rows.values()].find((r) =>
          Object.entries(filter).every(([k, v]) => r[k] === v),
        ) ?? null,
      ),
    create: async (row: Record<string, unknown>) => {
      if (
        [...rows.values()].some(
          (r) =>
            (r.id === row.id && r.version === row.version) ||
            r.artifact === row.artifact,
        )
      )
        throw new Error("duplicate");
      rows.set(String(row.artifact), structuredClone(row));
      return row;
    },
    native: {
      updateOne: async (
        filter: Record<string, unknown>,
        update: { $set: object; $inc: { revision: number } },
      ) => {
        const row = rows.get(String(filter.artifact));
        if (
          !row ||
          row.state !== filter.state ||
          row.revision !== filter.revision
        )
          return { matchedCount: 0 };
        rows.set(String(filter.artifact), {
          ...row,
          ...update.$set,
          revision: Number(row.revision) + update.$inc.revision,
        });
        return { matchedCount: 1 };
      },
      aggregate: async () =>
        [...rows.values()].filter((r) => r.state === "published"),
    },
  };
  const publisher = () => ({
    authorize: async () => {
      if (!approved)
        throw new StoreError({ code: "publisher_unapproved", statusCode: 403 });
    },
  });
  const services = {
    crypto: { verify: async () => structuredClone(current) },
    artifacts: {
      put: async (b: Buffer, a: string) => {
        objects.set(a, Buffer.from(b));
      },
      get: async (a: string) => {
        const b = objects.get(a);
        if (!b) throw new Error("missing");
        return Buffer.from(b);
      },
    },
  };
  const service = () =>
    new CatalogueService(
      { repository: data } as never,
      publisher as never,
      () => services,
    );
  return {
    rows,
    objects,
    data,
    service,
    setCurrent: (r: VerifiedRelease) => {
      current = r;
    },
    revoke: () => {
      approved = false;
    },
  };
}
test("verified draft survives a new service owner, publishes idempotently and withdrawal is terminal", async () => {
  // Route denial and unforgeable authority are exercised above. This fixture
  // isolates persistence/crypto ownership; real signed packages are tested by crypto.test.
  const authority = mock.method(
    authorities,
    "requireAuthority",
    () => "fixture-reviewer",
  );
  try {
    const f = fixture(),
      first = f.service();
    const candidate = await first.stage("YQ==", {} as Authority);
    assert.equal(f.rows.get(candidate.artifact)?.state, "draft");
    await assert.rejects(first.download(candidate.artifact));
    assert.equal((await first.list()).items.length, 0);
    const restarted = f.service();
    assert.equal(
      (await restarted.candidate(candidate.artifact, {} as Authority)).state,
      "draft",
    );
    assert.deepEqual(
      await restarted.publishDraft(candidate.artifact, {} as Authority),
      candidate,
    );
    assert.deepEqual(
      await restarted.publishDraft(candidate.artifact, {} as Authority),
      candidate,
    );
    assert.equal(f.rows.get(candidate.artifact)?.state, "published");
    assert.equal(
      (await restarted.candidate(candidate.artifact, {} as Authority)).state,
      "published",
    );
    assert.equal((await restarted.list()).items.length, 1);
    assert.deepEqual(
      await restarted.download(candidate.artifact),
      Buffer.from("a"),
    );
    await restarted.withdraw(candidate.artifact, {} as Authority);
    assert.equal((await restarted.list()).items.length, 0);
    await assert.rejects(restarted.download(candidate.artifact));
    await assert.rejects(
      restarted.publishDraft(candidate.artifact, {} as Authority),
    );
    await assert.rejects(restarted.publish("YQ==", {} as Authority));
    assert.deepEqual(
      await restarted.withdraw(candidate.artifact, {} as Authority),
      { artifact: candidate.artifact, withdrawn: true },
    );
    f.setCurrent(verified("1", hex(8)));
    await assert.rejects(restarted.stage("YQ==", {} as Authority));
  } finally {
    authority.mock.restore();
  }
});
test("draft approval rechecks publisher and exact signed identity; stale CAS never overwrites a winner", async () => {
  const authority = mock.method(
    authorities,
    "requireAuthority",
    () => "fixture-reviewer",
  );
  try {
    const f = fixture(),
      service = f.service();
    const draft = await service.stage("YQ==", {} as Authority);
    f.setCurrent({ ...verified(), publisher: hex(5) });
    await assert.rejects(service.publishDraft(draft.artifact, {} as Authority));
    assert.equal(f.rows.get(draft.artifact)?.state, "draft");
    f.setCurrent(verified());
    f.revoke();
    await assert.rejects(service.publishDraft(draft.artifact, {} as Authority));
    const repo = new CatalogueRepository(f.data as never);
    const stale = structuredClone(f.rows.get(draft.artifact)!);
    f.rows.set(draft.artifact, { ...stale, state: "withdrawn", revision: 2 });
    await assert.rejects(repo.transition(stale, "published", "reviewer"));
    assert.equal(f.rows.get(draft.artifact)?.state, "withdrawn");
  } finally {
    authority.mock.restore();
  }
});
test("withdrawal during a public object read erases the returned buffer and refuses delivery", async () => {
  const f = fixture();
  const release = verified();
  f.rows.set(release.artifact, {
    ...release,
    ...{ version: "1", state: "published", revision: 1 },
  });
  const buffer = Buffer.from("private-object-buffer");
  const service = new CatalogueService(
    { repository: f.data } as never,
    () => ({ authorize: async () => {} }) as never,
    () => ({
      crypto: { verify: async () => release },
      artifacts: {
        put: async () => {},
        get: async () => {
          f.rows.get(release.artifact)!.state = "withdrawn";
          return buffer;
        },
      },
    }),
  );
  await assert.rejects(service.download(release.artifact));
  assert(buffer.every((b) => b === 0));
});
