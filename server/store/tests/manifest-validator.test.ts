import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, writeFile, rm } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { ManifestValidator } from "../src/services/crypto/manifest-validator";

test("the native Rust health command may exit immediately without consuming stdin", async () => {
  const root = path.resolve(__dirname, "../../../..");
  const validator = new ManifestValidator(
    path.join(root, "target/debug/gen-app-tool"),
  );
  try {
    for (let attempt = 0; attempt < 4; attempt++) await validator.health();
    await assert.rejects(
      validator.validate(new Uint8Array([0])),
      /package_invalid/,
    );
  } finally {
    validator.close();
  }
});

test("Rust subprocess contract bounds concurrency, deadline and output; shutdown rejects pending work", async () => {
  const dir = await mkdtemp(path.join(os.tmpdir(), "ogen-validator-"));
  const script = path.join(dir, "validator");
  const write = async (body: string) =>
    writeFile(
      script,
      `#!${process.execPath}\nprocess.stdin.resume();\n${body}\n`,
      { mode: 0o700 },
    );
  try {
    await write("setInterval(()=>{},1000);");
    const validator = new ManifestValidator(script);
    const jobs = [validator.health(), validator.health()];
    // Attach rejection observers before deliberately terminating children.
    const finished = Promise.allSettled(jobs);
    await assert.rejects(validator.health(), /busy/);
    validator.close();
    const results = await finished;
    assert(results.every((r) => r.status === "rejected"));
    const timeout = new ManifestValidator(script);
    try {
      await assert.rejects(timeout.health(), /timeout/);
    } finally {
      timeout.close();
    }
    await write('process.stdout.write("x".repeat(4096));');
    const noisy = new ManifestValidator(script);
    try {
      await assert.rejects(noisy.health(), /output/);
    } finally {
      noisy.close();
    }
    const relative = new ManifestValidator("./publisher-selected-binary");
    try {
      await assert.rejects(relative.health(), /unavailable/);
    } finally {
      relative.close();
    }
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("the version6 validator response carries one strictly bounded project identity or explicit legacy null", async () => {
  const dir = await mkdtemp(path.join(os.tmpdir(), "ogen-validator-project-"));
  const script = path.join(dir, "validator");
  const expected = {
    schema: "ogen-project-metadata:1",
    project: "ab".repeat(32),
    revision: "7",
    sourceDigest: "cd".repeat(32),
    programDigest: "ef".repeat(32),
  };
  const check = async (value: unknown) => {
    const output = "ogen-package-valid:6\n" + JSON.stringify(value) + "\n";
    await writeFile(
      script,
      `#!${process.execPath}\nprocess.stdin.on('end',()=>process.stdout.write(${JSON.stringify(output)}));process.stdin.resume();\n`,
      { mode: 0o700 },
    );
    const validator = new ManifestValidator(script);
    try {
      return await validator.validatePackage(new Uint8Array(16));
    } finally {
      validator.close();
    }
  };
  try {
    assert.equal(await check(null), undefined);
    assert.deepEqual(await check(expected), expected);
    for (const bad of [
      [],
      {},
      { ...expected, arbitrary: true },
      { ...expected, revision: "18446744073709551616" },
      { ...expected, project: "00".repeat(32) },
      { ...expected, sourceDigest: "xyz" },
    ])
      await assert.rejects(check(bad), /package_invalid/);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});
