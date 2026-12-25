import { test, mock } from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, rm, writeFile, readFile } from "node:fs/promises";
import path from "node:path";
import os from "node:os";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import Gen, {
  enforceRouteContract,
  type TController,
} from "@ogen-technologies/gen-node";
import "../src/core/system/_controllers/system.ctrl";
import { SystemObjects } from "../src/services/system/objects";
import { SystemValidator } from "../src/services/system/validator";
import { SystemRepository } from "../src/core/system/system.repository";
import { SystemService } from "../src/core/system/system.service";
import {
  EMPTY_CHECKPOINT,
  CHUNK_BYTES,
  type Bundle,
  type Head,
} from "../src/core/system/system.entity";
import type { Authority } from "../src/services/authority";
import * as authorities from "../src/services/authority";
const hash = (bytes: Buffer) =>
  createHash("sha256").update(bytes).digest("hex");
function canonical(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`;
  if (value && typeof value === "object")
    return `{${Object.keys(value)
      .sort()
      .map(
        (k) =>
          `${JSON.stringify(k)}:${canonical((value as Record<string, unknown>)[k])}`,
      )
      .join(",")}}`;
  return JSON.stringify(value);
}
test("system writes demand separate Admin capabilities and reject forged principals", async () => {
  for (const operation of [
    "system.chunks.upload",
    "system.releases.publish",
    "system.releases.promote",
    "system.releases.withdraw",
  ]) {
    const route = (Gen.controllers as TController[]).find(
      (c) => c.route.contract?.operationId === operation,
    )!;
    assert(route);
    assert.equal(route.route.contract?.auth, "admin");
    await assert.rejects(
      enforceRouteContract({
        gen: Gen.node,
        controller: route,
        request: {
          headers: {},
          query: {},
          params: {},
          body: {},
          adminActorUserUid: "forged",
        },
      }),
    );
  }
  const service = new SystemService({ repository: {} } as never);
  await assert.rejects(service.upload("YQ==", {} as Authority));
  await assert.rejects(
    service.withdraw("stable/qemu-virt/gic2", {} as Authority),
  );
});
test("system objects are deduplicated, bounded, fully hashed and streamable from a resume offset", async () => {
  const folder = await mkdtemp(path.join(os.tmpdir(), "ogen-system-objects-"));
  try {
    const objects = new SystemObjects(folder);
    const first = Buffer.alloc(CHUNK_BYTES, 7);
    const last = Buffer.from("tail");
    const chunks = [await objects.put(first), await objects.put(last)];
    assert.equal(await objects.put(first), chunks[0]);
    const payload = Buffer.concat([first, last]);
    const digest = hash(payload);
    await objects.verify(chunks, digest, payload.length);
    await assert.rejects(
      objects.verify(chunks, "0".repeat(64), payload.length),
    );
    await assert.rejects(objects.put(Buffer.alloc(CHUNK_BYTES + 1)));
    const head: Head = {
      revision: 1,
      payload: {
        bundle: {} as Bundle,
        withdrawn: false,
        chunks,
        verified: {
          schema: 1,
          release: {},
          target: "stable/qemu-virt/gic2",
          sha256: digest,
          bytes: payload.length,
          checkpoint: EMPTY_CHECKPOINT,
        },
      },
    };
    const service = new SystemService(
      { repository: { findOne: async () => head } } as never,
      objects,
    );
    const download = await service.download(
      "stable/qemu-virt/gic2",
      digest,
      `bytes=${CHUNK_BYTES - 3}-${payload.length - 1}`,
    );
    const received: Buffer[] = [];
    for await (const bytes of download.stream) received.push(bytes);
    assert.deepEqual(
      Buffer.concat(received),
      payload.subarray(CHUNK_BYTES - 3),
    );
    const bounded = await service.download(
      "stable/qemu-virt/gic2",
      digest,
      `bytes=${CHUNK_BYTES - 2}-${CHUNK_BYTES}`,
    );
    const window: Buffer[] = [];
    for await (const bytes of bounded.stream) window.push(bytes);
    assert.deepEqual(
      Buffer.concat(window),
      payload.subarray(CHUNK_BYTES - 2, CHUNK_BYTES + 1),
    );
    await assert.rejects(
      service.download(
        "stable/qemu-virt/gic2",
        digest,
        `bytes=0-${payload.length}`,
      ),
    );
    head.payload.withdrawn = true;
    await assert.rejects(
      service.download(
        "stable/qemu-virt/gic2",
        digest,
        `bytes=0-${payload.length - 1}`,
      ),
    );
    await writeFile(path.join(folder, chunks[0]!), Buffer.from("corrupted"));
    await assert.rejects(objects.get(chunks[0]!));
  } finally {
    await rm(folder, { recursive: true, force: true });
  }
});
test("publication head compare-and-swap rejects a concurrent winner", async () => {
  const repository = new SystemRepository({
    native: { updateOne: async () => ({ matchedCount: 0 }) },
  } as never);
  const head = { revision: 3, payload: { withdrawn: false } } as Head;
  await assert.rejects(
    repository.advance("stable/qemu-virt/gic2", head, head.payload, "operator"),
  );
});
test("publication verifies real ML-DSA threshold metadata with the same native contract", async () => {
  const folder = await mkdtemp(
    path.join(os.tmpdir(), "ogen-system-signatures-"),
  );
  const tool = path.resolve("../../target/debug/gen-update-tool");
  const run = (...args: string[]) =>
    execFileSync(tool, args, { timeout: 15000, maxBuffer: 16384 });
  try {
    const keys: Record<string, unknown> = {};
    const ids: string[] = [];
    for (let i = 0; i < 5; i++) {
      const file = path.join(folder, String(i));
      run("keygen", `${file}.sealed`, `${file}.wrapping`, `${file}.public`);
      const bytes = await readFile(`${file}.public`);
      const id = hash(bytes);
      keys[id] = JSON.parse(bytes.toString());
      ids.push(id);
    }
    async function sign(label: string, signed: object, signers: number[]) {
      let current = path.join(folder, `${label}.unsigned`);
      await writeFile(current, canonical({ signed, signatures: [] }));
      for (const i of signers) {
        const next = path.join(folder, `${label}.${i}`);
        run(
          "sign",
          current,
          path.join(folder, `${i}.sealed`),
          path.join(folder, `${i}.wrapping`),
          next,
        );
        current = next;
      }
      return { file: current, bytes: await readFile(current) };
    }
    const expires = new Date(Date.now() + 86400000)
      .toISOString()
      .replace(/\.\d{3}Z$/, "Z");
    const base = { spec_version: "1.0.37", version: 1, expires };
    const root = await sign(
      "root",
      {
        ...base,
        _type: "root",
        consistent_snapshot: true,
        keys,
        roles: {
          root: { keyids: ids.slice(0, 3), threshold: 2 },
          targets: { keyids: [ids[3]], threshold: 1 },
          snapshot: { keyids: [ids[4]], threshold: 1 },
          timestamp: { keyids: [ids[4]], threshold: 1 },
        },
      },
      [0, 1],
    );
    const target = "experimental/qemu-virt/gic2";
    const release = {
      schema: 1,
      os_version: "1.0.0",
      sequence: 2,
      device: "qemu-virt",
      variant: "gic2",
      architecture: "aarch64",
      bsp_revision: "1",
      source_sha256: "a".repeat(64),
      configuration_sha256: "b".repeat(64),
      toolchain_sha256: "c".repeat(64),
      firmware_sha256: [],
      data_schema: 1,
      rollback_data_schema: 1,
      provisioning_abi: 1,
      scope: "target",
    };
    const targets = await sign(
      "targets",
      {
        ...base,
        _type: "targets",
        targets: {
          [target]: {
            length: 6,
            hashes: { sha256: hash(Buffer.from("kernel")) },
            custom: { ogen: release },
          },
        },
      },
      [3],
    );
    const snapshot = await sign(
      "snapshot",
      {
        ...base,
        _type: "snapshot",
        meta: {
          "targets.json": {
            version: 1,
            length: targets.bytes.length,
            hashes: { sha256: hash(targets.bytes) },
          },
        },
      },
      [4],
    );
    const timestamp = await sign(
      "timestamp",
      {
        ...base,
        _type: "timestamp",
        meta: {
          "snapshot.json": {
            version: 1,
            length: snapshot.bytes.length,
            hashes: { sha256: hash(snapshot.bytes) },
          },
        },
      },
      [4],
    );
    const bundle = {
      target,
      targets: JSON.parse(targets.bytes.toString()),
      snapshot: JSON.parse(snapshot.bytes.toString()),
      timestamp: JSON.parse(timestamp.bytes.toString()),
    };
    const validator = new SystemValidator(tool, root.file, hash(root.bytes));
    const verified = await validator.verify(bundle, EMPTY_CHECKPOINT);
    assert.equal(verified.sha256, hash(Buffer.from("kernel")));
    assert.deepEqual(verified.release, release);
    // Exercise domain persistence independently of the Admin boundary tested
    // above; signatures and target verification still use the native helper.
    const records = new Map<string, Record<string, any>>();
    const data = {
      findOne: async ({ id }: { id: string }) =>
        structuredClone(records.get(id) ?? null),
      create: async (row: Record<string, any>) => {
        if (records.has(row.id)) throw new Error("duplicate");
        records.set(row.id, structuredClone(row));
        return row;
      },
      native: {
        updateOne: async (
          filter: Record<string, any>,
          update: Record<string, any>,
        ) => {
          const row = records.get(filter.id);
          if (!row || row.revision !== filter.revision)
            return { matchedCount: 0 };
          records.set(filter.id, {
            ...row,
            ...structuredClone(update.$set),
            revision: row.revision + update.$inc.revision,
          });
          return { matchedCount: 1 };
        },
      },
    };
    const objects = new SystemObjects(path.join(folder, "objects"));
    const service = new SystemService(
      { repository: data } as never,
      objects,
      validator,
    );
    const authority = mock.method(
      authorities,
      "requireAuthority",
      () => "fixture-admin",
    );
    try {
      const chunk = await service.upload(
        Buffer.from("kernel").toString("base64"),
        {} as Authority,
      );
      const nativeVerify = validator.verify.bind(validator);
      const clock = mock.method(
        validator,
        "verify",
        async (...args: Parameters<SystemValidator["verify"]>) => {
          const result = await nativeVerify(...args);
          result.checkpoint.observed_time -= 1;
          return result;
        },
      );
      let first;
      try {
        first = await service.publish(bundle, [chunk.sha256], {} as Authority);
      } finally {
        clock.mock.restore();
      }
      assert.deepEqual(
        await service.publish(bundle, [chunk.sha256], {} as Authority),
        first,
      );
      assert.equal(records.get(`head:${target}`)?.revision, 2);
      await service.withdraw(target, {} as Authority);
      await assert.rejects(service.metadata(target, "timestamp"));
      await assert.rejects(
        service.publish(bundle, [chunk.sha256], {} as Authority),
      );
      assert.equal(records.get(`head:${target}`)?.payload.withdrawn, true);
    } finally {
      authority.mock.restore();
    }
    bundle.targets.signed.targets[target].length = 7;
    await assert.rejects(validator.verify(bundle, verified.checkpoint));
    validator.close();
    const wrong = new SystemValidator(tool, root.file, "0".repeat(64));
    await assert.rejects(wrong.verify(bundle, EMPTY_CHECKPOINT));
    wrong.close();
  } finally {
    await rm(folder, { recursive: true, force: true });
  }
});
