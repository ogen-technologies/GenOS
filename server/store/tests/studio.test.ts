import test from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, readFile, writeFile, rm } from "node:fs/promises";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { randomBytes } from "node:crypto";
import { tmpdir } from "node:os";
import path from "node:path";
import { StoreCrypto } from "../src/services/crypto/crypto";
import { ArtifactStore } from "../src/services/artifacts/artifacts";
import { ManifestValidator } from "../src/services/crypto/manifest-validator";
import {
  deriveCompatibility,
  compatible,
  target,
} from "../src/core/catalog/compatibility";
import { verifyPackage, hash } from "../src/core/catalog/package";

test("actual Rust Studio programs cross WASM signatures and the canonical validator for both ISA without weakening legacy clients", async () => {
  const directory = await mkdtemp(path.join(tmpdir(), "ogen-studio-store-"));
  let crypto: StoreCrypto | undefined;
  try {
    const root = path.resolve(__dirname, "../../../..");
    await promisify(execFile)(
      "cargo",
      [
        "run",
        "--locked",
        "--offline",
        "--quiet",
        "-p",
        "gen-package",
        "--example",
        "studio_fixture",
        "--",
        directory,
      ],
      { cwd: root },
    );
    const expected = JSON.parse(
      await readFile(path.join(directory, "metadata.json"), "utf8"),
    );
    const key = path.join(directory, "store.key");
    await writeFile(key, randomBytes(64), { mode: 0o600 });
    crypto = new StoreCrypto(key);
    const artifacts = new ArtifactStore(
      path.join(directory, "objects"),
      crypto,
    );
    for (const [file, architecture] of [
      ["arm.gapp", "aarch64"],
      ["x86.gapp", "x86_64"],
    ] as const) {
      const bytes = await readFile(path.join(directory, file));
      const verified = await crypto.verify(bytes);
      assert.equal(verified.manifest.abi, 6);
      assert.equal(verified.manifest.target!.architecture, architecture);
      assert.deepEqual(verified.project, expected);
      assert.equal(verified.programDigest, expected.programDigest);
      const projection = deriveCompatibility(verified.manifest);
      assert.equal(projection.sceneAbi, 6);
      const selected = target({
        architecture,
        sceneAbi: 6,
        surface: "windowed",
        width: 800,
        height: 600,
      });
      assert(
        compatible(verified as unknown as Record<string, unknown>, selected),
      );
      assert(
        !compatible(verified as unknown as Record<string, unknown>, {
          ...selected,
          sceneAbi: 5,
        }),
      );
      await artifacts.put(bytes, verified.artifact);
      assert.deepEqual(await artifacts.get(verified.artifact), bytes);
      const programAt = bytes.length - bytes.readUInt32LE(20);
      const modified = Buffer.from(bytes);
      modified[programAt + 8]! ^= 1; // Valid IR, changed project identity, unchanged signature.
      await assert.rejects(crypto.verify(modified));
      const wrongIsa = Buffer.from(bytes);
      const elfAt = 24 + bytes.readUInt32LE(8) + 1952 + 3309;
      wrongIsa.writeUInt16LE(architecture === "aarch64" ? 62 : 183, elfAt + 18);
      assert.throws(() => verifyPackage(wrongIsa, () => true), /elf_invalid/);
      const invalid = Buffer.from(bytes);
      invalid[programAt] = 0;
      const validator = new ManifestValidator(
        path.join(root, "target/debug/gen-app-tool"),
      );
      try {
        await assert.rejects(
          validator.validatePackage(invalid),
          /package_invalid/,
        );
      } finally {
        validator.close();
      }
      const bound = Buffer.from(bytes);
      bound.writeUInt32LE(1024 * 1024 + 1, 20);
      assert.throws(() => verifyPackage(bound, () => true), /package_invalid/);
      assert.equal(verified.artifact, hash(bytes).toString("hex"));
    }
    const other = await crypto.verify(
      await readFile(path.join(directory, "other-project.gapp")),
    );
    assert.notEqual(other.project!.project, expected.project);
    assert.notEqual(other.project!.sourceDigest, expected.sourceDigest);
  } finally {
    await crypto?.close();
    await rm(directory, { recursive: true, force: true });
  }
});
