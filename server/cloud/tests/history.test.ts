import test from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { WalletService } from "../src/core/wallet/wallet.service";
import { authority } from "../src/services/authority";
import type {
  Repository,
  Transaction,
} from "../src/services/persistence/records";
import { SqliteFixture } from "./support/repository";
const h = (n: number) => n.toString(16).padStart(64, "0");
test("descending history performs at most eight indexed audit reads and rejects gaps, stale cursors and revoked callers", async () => {
  const folder = await mkdtemp(path.join(tmpdir(), "ogen-cloud-history-"));
  const source = new SqliteFixture(path.join(folder, "history.sqlite"));
  let auditReads = 0,
    pages = 0;
  const repository: Repository = {
    run: <T>(work: (tx: Transaction) => Promise<T>) =>
      source.run((tx) =>
        work({
          ...tx,
          read: async (key) => {
            if (key.startsWith("audit:")) auditReads++;
            return tx.read(key);
          },
          page: async (...args) => {
            pages++;
            return tx.page(...args);
          },
        }),
      ),
  };
  try {
    await source.run(async (tx) => {
      await tx.insert({
        key: `account:${h(1)}`,
        kind: "account",
        account: h(1),
        revision: 1,
        payload: { active: true },
      });
      await tx.insert({
        key: `device:${h(2)}`,
        kind: "device",
        account: h(1),
        revision: 1,
        payload: { active: true, deviceId: h(2), epoch: 1 },
      });
      await tx.insert({
        key: `session:${h(3)}`,
        kind: "session",
        account: h(1),
        revision: 1,
        payload: {
          active: true,
          deviceId: h(2),
          deviceEpoch: 1,
          issuedAt: 900,
          expiresAt: 2000,
        },
      });
      await tx.insert({
        key: `wallet:${h(1)}`,
        kind: "wallet",
        account: h(1),
        revision: 257,
        payload: { sequence: 257, head: h(4) },
      });
      for (let n = 1; n <= 257; n++)
        await tx.insert({
          key: `audit:${h(1)}:${String(n).padStart(16, "0")}`,
          kind: "audit",
          account: h(1),
          revision: 1,
          payload: { sequence: n },
        });
    });
    const wallet = new WalletService(repository, () => 1000);
    const proof = authority({
      account: h(1),
      device: h(2),
      session: h(3),
      epoch: 1,
    });
    const first = await wallet.history(proof, 258, 8);
    assert.deepEqual(
      first.items.map((row) => row.sequence),
      [257, 256, 255, 254, 253, 252, 251, 250],
    );
    assert.equal(first.next, 249);
    assert.equal(auditReads, 8);
    assert.equal(pages, 0, "no collection scan or large sort");
    auditReads = 0;
    const second = await wallet.history(proof, 250, 8);
    assert.equal(second.items[0]!.sequence, 249);
    assert.equal(auditReads, 8);
    await source.run(async (tx) => {
      for (const [n, format, status, expiresAt, recipient] of [
        [9, 2, "active", 0, h(2)],
        [10, 2, "active", 0, h(7)],
        [11, 2, "active", 999, h(2)],
        [12, 1, "active", 0, h(2)],
        [13, 2, "revoked", 0, h(2)],
      ] as const)
        await tx.insert({
          key: `key:${h(1)}:${h(n)}`,
          kind: "key",
          account: h(1),
          revision: 1,
          payload: {
            keyId: h(n),
            format,
            status,
            policy: 1,
            notBefore: 0,
            expiresAt,
            recipients: [{ deviceId: recipient }],
          },
        });
    });
    const listed = await wallet.list(proof);
    assert.deepEqual(
      listed.items.map((row) => row.importable),
      [true, false, false, false, false],
      "preflight never invites an unauthorized, expired, revoked or legacy portable read",
    );
    for (const [before, limit] of [
      [259, 8],
      [0, 8],
      [258, 9],
    ])
      await assert.rejects(wallet.history(proof, before!, limit!));
    // A missing indexed row is an availability failure, never a shorter valid
    // history. Use a distinct valid account head whose audit row is absent.
    await source.run(async (tx) => {
      const head = (await tx.read(`wallet:${h(1)}`))!;
      await tx.replace(
        { ...head, revision: 258, payload: { sequence: 258, head: h(5) } },
        head.revision,
      );
    });
    await assert.rejects(wallet.history(proof, 259, 8));
    await source.run(async (tx) => {
      const device = (await tx.read(`device:${h(2)}`))!;
      await tx.replace(
        {
          ...device,
          revision: device.revision + 1,
          payload: { ...device.payload, active: false, epoch: 2 },
        },
        device.revision,
      );
    });
    auditReads = 0;
    await assert.rejects(wallet.history(proof, 258, 8));
    assert.equal(auditReads, 0);
  } finally {
    source.close();
    await rm(folder, { recursive: true, force: true });
  }
});
