import test from "node:test";
import assert from "node:assert/strict";
import type { IDataRepository } from "@ogen-technologies/gen-node/data";
import { MongoRepository } from "../src/services/persistence/mongo";
import type { RecordRow } from "../src/services/persistence/records";
test("Mongo adapter creates required indexes before transactions, supplies majority/snapshot and CAS, and always closes sessions", async () => {
  let indexed = false,
    closed = 0,
    options: unknown,
    filter: unknown,
    update: unknown;
  const rows = new Map<string, RecordRow>();
  const session = {
    withTransaction: async (work: () => Promise<unknown>, value: unknown) => {
      assert(indexed);
      options = value;
      return work();
    },
    endSession: async () => {
      closed++;
    },
  };
  const query = (value: unknown) => {
    const q = {
      session: () => q,
      lean: () => q,
      maxTimeMS: (ms: number) => {
        assert.equal(ms, 5000);
        return q;
      },
      sort: () => q,
      limit: () => q,
      exec: async () => value,
    };
    return q;
  };
  const native = {
    db: { startSession: async () => session },
    createIndexes: async () => {
      indexed = true;
    },
    findOne: ({ key }: { key: string }) => query(rows.get(key) ?? null),
    find: () => query([...rows.values()]),
    create: async (values: RecordRow[]) => {
      values.forEach((r) => rows.set(r.key, r));
    },
    updateOne: async (f: unknown, u: unknown) => {
      filter = f;
      update = u;
      return { matchedCount: 1 };
    },
  };
  const repository = new MongoRepository({
    native,
  } as unknown as IDataRepository);
  await repository.run(async (tx) => {
    await tx.insert({
      key: "test",
      kind: "rate",
      account: "",
      revision: 1,
      payload: { expiresAt: 100, count: 1 },
    });
    await tx.replace(
      {
        key: "test",
        kind: "rate",
        account: "",
        revision: 2,
        payload: { expiresAt: 100, count: 2 },
      },
      1,
    );
    await tx.page("rate", "", "", 8);
  });
  assert.deepEqual(filter, { key: "test", revision: 1 });
  assert.equal(
    (update as { $set: { revision: number; expiresAt: Date } }).$set.revision,
    2,
  );
  assert.equal(
    (update as { $set: { expiresAt: Date } }).$set.expiresAt.getTime(),
    100000,
  );
  assert.deepEqual(options, {
    readConcern: { level: "snapshot" },
    writeConcern: { w: "majority", j: true },
    maxCommitTimeMS: 5000,
    timeoutMS: 10000,
  });
  assert.equal(closed, 1);
  await assert.rejects(
    repository.run(async () => {
      throw new Error("fail");
    }),
  );
  assert.equal(closed, 2);
  const bad = new MongoRepository({ native: {} } as unknown as IDataRepository);
  await assert.rejects(bad.run(async () => undefined));
});
test("authority fences issue a real compare-and-swap increment and reject an intervening revocation", async () => {
  let revision = 7,
    closed = 0;
  let updateSeen: unknown;
  const native = {
    db: {
      startSession: async () => ({
        withTransaction: async (work: () => Promise<unknown>) => work(),
        endSession: async () => {
          closed++;
        },
      }),
    },
    createIndexes: async () => {},
    updateOne: async (filter: { revision: number }, update: unknown) => {
      updateSeen = update;
      if (filter.revision !== revision) return { matchedCount: 0 };
      revision++;
      return { matchedCount: 1 };
    },
  };
  const repository = new MongoRepository({
    native,
  } as unknown as IDataRepository);
  await repository.run((tx) => tx.fence("device:test", 7));
  assert.deepEqual(updateSeen, { $inc: { revision: 1 } });
  revision = 9;
  await assert.rejects(repository.run((tx) => tx.fence("device:test", 8)));
  assert.equal(revision, 9);
  assert.equal(closed, 2);
});
