import { parentPort } from "node:worker_threads";
import { createRequire } from "node:module";
import { readFile } from "node:fs/promises";
import {
  initGenCypherWasm,
  GenCypherVaultWasm,
} from "@ogen-technologies/gen-cypher/wasm";
const require = createRequire(import.meta.url);
const engine = await initGenCypherWasm({
  moduleOrPath: await readFile(
    require.resolve("@ogen-technologies/gen-cypher/wasm/gen_cypher_wasm_bg.wasm"),
  ),
});
const manifest = JSON.parse(
  await readFile(
    require.resolve("@ogen-technologies/gen-cypher/wasm/manifest.json"),
    "utf8",
  ),
);
if (
  engine.version !== 3 ||
  engine.suiteId !== 0x0309 ||
  manifest.packageVersion !== "7.0.0" ||
  manifest.suiteId !== 0x0309 ||
  manifest.abi !== 3
)
  throw new Error("cloud_crypto_profile_mismatch");
const vault = new GenCypherVaultWasm();
parentPort!.on(
  "message",
  (job: {
    id: number;
    publicKey: Uint8Array;
    message: Uint8Array;
    signature: Uint8Array;
    context: string;
  }) => {
    let valid = false;
    try {
      if (
        job.publicKey.length === 1952 &&
        job.signature.length === 3309 &&
        job.message.length <= 32768 &&
        [
          "ogen.cloud.authentication.v1",
          "ogen.cloud.portfolio.manifest.v2",
          "ogen.cloud.recovery.kit.v2",
          "ogen.cloud.recovery.proof.v2",
          "ogen.cloud.device.approval.v2",
          "ogen.push.publish.v1",
          "ogen.store.publisher.proof.v1",
        ].includes(job.context)
      )
        valid = vault.verify(
          job.publicKey,
          job.message,
          job.signature,
          new TextEncoder().encode(job.context),
        );
    } catch {
      valid = false;
    } finally {
      job.message.fill(0);
      job.signature.fill(0);
    }
    parentPort!.postMessage({ id: job.id, valid });
  },
);
parentPort!.postMessage({ ready: true });
