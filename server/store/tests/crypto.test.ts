import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, writeFile, readFile, rm, readdir } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { randomBytes } from "node:crypto";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
const execute = promisify(execFile);
import { ManifestValidator } from "../src/services/crypto/manifest-validator";
import { StoreCrypto } from "../src/services/crypto/crypto";
import { ArtifactStore } from "../src/services/artifacts/artifacts";
import { hash } from "../src/core/catalog/package";
import { parseManifest } from "../src/core/catalog/package";
import { verifyPackage } from "../src/core/catalog/package";
import { PublisherEntity } from "../src/core/publishers/publishers.entity";
import { CRYPTO_SUITE } from "../src/services/crypto/profile";

test("Rust signed ARM64 package is verified by the published Gen-Cypher WASM; artifact encryption binds its identity", async () => {
  const directory = await mkdtemp(path.join(tmpdir(), "ogen-store-test-"));
  let crypto: StoreCrypto | undefined;
  try {
    const root = path.resolve(__dirname, "../../../..");
    const tool = path.join(root, "target/debug/gen-app-tool");
    const key = path.join(directory, "publisher.sealed"),
      recovery = path.join(directory, "publisher.recovery"),
      file = path.join(directory, "counter.ogenapp"),
      storeKey = path.join(directory, "store.key");
    await execute(tool, ["keygen", key, recovery]);
    await execute(tool, [
      "pack",
      path.join(root, "user/counter/manifest.json"),
      path.join(
        root,
        "target/user/aarch64-unknown-none-softfloat/release/gen-user-counter",
      ),
      key,
      recovery,
      file,
    ]);
    const native = JSON.parse(
      (await execute(tool, ["inspect", file], { encoding: "utf8" })).stdout,
    );
    const bytes = await readFile(file);
    await writeFile(storeKey, randomBytes(64), { mode: 0o600 });
    crypto = new StoreCrypto(storeKey);
    const verified = await crypto.verify(bytes);
    assert.equal(verified.id, native.id);
    assert.equal(verified.artifact, native.artifact);
    assert.equal(verified.publisher, native.publisher);
    // Even a publisher-signed unsupported ISA cannot enter the catalogue.
    // The test callback isolates the post-signature executable validation.
    const wrongArchitecture = Buffer.from(bytes);
    const header = wrongArchitecture[5] === 2 ? 20 : 16;
    const elfStart = header + wrongArchitecture.readUInt32LE(8) + 1952 + 3309;
    wrongArchitecture.writeUInt16LE(62, elfStart + 18); // ELF EM_X86_64.
    assert.throws(
      () => verifyPackage(wrongArchitecture, () => true),
      /elf_invalid/,
    );
    assert.equal(
      PublisherEntity.validate(verified.publicKey, "Ogen").fingerprint,
      verified.publisher,
    );
    const tampered = Buffer.from(bytes);
    tampered[tampered.length - 1]! ^= 1;
    await assert.rejects(crypto.verify(tampered));
    const artifacts = new ArtifactStore(
      path.join(directory, "objects"),
      crypto,
    );
    await artifacts.put(bytes, verified.artifact);
    assert.deepEqual(await artifacts.get(verified.artifact), bytes);
    await artifacts.put(bytes, verified.artifact);
    assert.equal((await readdir(path.join(directory, "objects"))).length, 1);
    const encrypted = await readFile(
      path.join(directory, "objects", `${verified.artifact}.xgf3`),
    );
    assert(!encrypted.includes(Buffer.from("GAPP")));
    assert.equal(encrypted.subarray(0, 4).toString(), "XGF3");
    assert.equal(encrypted.readUInt16BE(6), CRYPTO_SUITE);
    const previousSuite = Buffer.from(encrypted);
    previousSuite.writeUInt16BE(0x0305, 6);
    await assert.rejects(crypto.open(previousSuite, verified.artifact));
    await assert.rejects(
      crypto.open(encrypted, hash(Buffer.from("wrong")).toString("hex")),
    );
    encrypted[encrypted.length - 1]! ^= 1;
    await assert.rejects(crypto.open(encrypted, verified.artifact));
    await assert.rejects(artifacts.get("../escape"));
    await assert.rejects(artifacts.put(bytes, "0".repeat(64)));
  } finally {
    await crypto?.close();
    await rm(directory, { recursive: true, force: true });
  }
});

test("crypto service refuses a readable-by-others server key", async () => {
  const directory = await mkdtemp(
    path.join(tmpdir(), "ogen-store-permissions-"),
  );
  const file = path.join(directory, "bad.key");
  await writeFile(file, randomBytes(64), { mode: 0o644 });
  const crypto = new StoreCrypto(file);
  try {
    await assert.rejects(crypto.ready);
    await assert.rejects(crypto.seal(Buffer.from("private"), "1".repeat(64)));
  } finally {
    await crypto.close();
    await rm(directory, { recursive: true, force: true });
  }
});

test("Rust v3 action/icon manifest crosses the store without unsigned metadata or web SVG markup", async () => {
  const directory = await mkdtemp(
    path.join(tmpdir(), "ogen-integrations-store-"),
  );
  let crypto: StoreCrypto | undefined;
  try {
    const root = path.resolve(__dirname, "../../../..");
    const tool = path.join(root, "target/debug/gen-app-tool");
    const key = path.join(directory, "publisher.sealed"),
      recovery = path.join(directory, "publisher.recovery"),
      file = path.join(directory, "counter.ogenapp"),
      storeKey = path.join(directory, "store.key");
    await execute(tool, ["keygen", key, recovery]);
    await execute(tool, [
      "pack",
      path.join(root, "user/counter/manifest-integrations.json"),
      path.join(
        root,
        "target/user/aarch64-unknown-none-softfloat/release/gen-user-counter",
      ),
      key,
      recovery,
      file,
    ]);
    const native = JSON.parse(
      (await execute(tool, ["inspect", file], { encoding: "utf8" })).stdout,
    );
    const bytes = await readFile(file);
    await writeFile(storeKey, randomBytes(64), { mode: 0o600 });
    crypto = new StoreCrypto(storeKey);
    const verified = await crypto.verify(bytes);
    assert.equal(verified.id, native.id);
    assert.equal(verified.artifact, native.artifact);
    const action = verified.manifest.integration!.actions[0]!;
    assert.equal(action.key, "increment");
    assert.equal(action.confirmation, "user");
    assert.equal(action.assistantAllowed, true);
    assert.equal(action.result, 1);
    assert.deepEqual(action.parameters, [
      { key: "amount", kind: 1, required: true },
    ]);
    assert.equal(
      verified.manifest.integration!.icons!.darkHash,
      hash(
        await readFile(path.join(root, "user/counter/icons/dark.svg")),
      ).toString("hex"),
    );
    assert(!JSON.stringify(verified.manifest).includes("<svg"));
    for (const needle of ["increment", "#A8EAD6", "#185E4D"]) {
      const changed = Buffer.from(bytes);
      const at = changed.indexOf(needle);
      assert(at >= 16);
      changed[at + 1]! ^= 1;
      await assert.rejects(crypto.verify(changed));
    }
    const encoded = bytes.subarray(16, 16 + bytes.readUInt32LE(8));
    const validator = new ManifestValidator(tool);
    try {
      await validator.health();
      await validator.validate(encoded);
      // Same-length, inert-looking path: the JS envelope accepts it but only
      // Rust knows the supported path grammar. No signature check is bypassed.
      const malformed = Buffer.from(encoded);
      const pathAt = malformed.indexOf("M ");
      assert(pathAt >= 0);
      malformed[pathAt] = "m".charCodeAt(0);
      parseManifest(malformed);
      await assert.rejects(validator.validate(malformed), /package_invalid/);
      await assert.rejects(
        validator.validate(Buffer.alloc(4097)),
        /package_invalid/,
      );
      await assert.rejects(
        validator.validate(encoded.subarray(0, encoded.length - 1)),
        /package_invalid/,
      );
    } finally {
      validator.close();
    }
    await assert.rejects(validator.validate(encoded), /unavailable/);
    const missing = new ManifestValidator(path.join(directory, "missing"));
    try {
      await assert.rejects(missing.health(), /unavailable/);
    } finally {
      missing.close();
    }

    for (let length = 0; length < encoded.length; length++)
      assert.throws(() => parseManifest(encoded.subarray(0, length)));
    assert.throws(() =>
      parseManifest(Buffer.concat([encoded, Buffer.from([0])])),
    );
    const unknown = Buffer.from(encoded);
    const version = unknown.indexOf(Buffer.from([9, 3, 10, 0x82]));
    assert(version > 0);
    unknown[version + 1] = 4;
    assert.throws(() => parseManifest(unknown));
  } finally {
    await crypto?.close();
    await rm(directory, { recursive: true, force: true });
  }
});

test("GAPP2 binds the ABI4 vector resource table and compiled payload to the signature", async () => {
  const directory = await mkdtemp(path.join(tmpdir(), "ogen-vector-store-"));
  let crypto: StoreCrypto | undefined;
  try {
    const root = path.resolve(__dirname, "../../../..");
    const tool = path.join(root, "target/debug/gen-app-tool");
    const key = path.join(directory, "publisher.sealed");
    const recovery = path.join(directory, "publisher.recovery");
    const file = path.join(directory, "vectors.ogenapp");
    const storeKey = path.join(directory, "store.key");
    await execute(tool, ["keygen", key, recovery]);
    await execute(tool, [
      "pack",
      path.join(root, "user/counter/manifest-vectors.json"),
      path.join(
        root,
        "target/user/aarch64-unknown-none-softfloat/release/gen-user-counter",
      ),
      key,
      recovery,
      file,
    ]);
    const bytes = await readFile(file);
    assert.equal(bytes[5], 2);
    await writeFile(storeKey, randomBytes(64), { mode: 0o600 });
    crypto = new StoreCrypto(storeKey);
    const verified = await crypto.verify(bytes);
    assert.equal(verified.manifest.abi, 4);
    const resources = verified.manifest.integration!.vectors!;
    assert.equal(resources.length, 1);
    assert.equal(resources[0]!.name, "activity");
    assert.equal(resources[0]!.id, 1);
    assert.match(resources[0]!.digest, /^[a-f0-9]{64}$/);
    assert(!JSON.stringify(verified.manifest).includes("<svg"));
    for (const offset of [16, bytes.indexOf("OGV2"), bytes.length - 1]) {
      assert(offset >= 0);
      const tampered = Buffer.from(bytes);
      tampered[offset]! ^= 1;
      await assert.rejects(crypto.verify(tampered));
    }
    await assert.rejects(crypto.verify(bytes.subarray(0, bytes.length - 1)));
  } finally {
    await crypto?.close();
    await rm(directory, { recursive: true, force: true });
  }
});
