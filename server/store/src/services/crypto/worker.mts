import { parentPort, workerData } from "node:worker_threads";
import { readFile, stat } from "node:fs/promises";
import { createRequire } from "node:module";
import { ARTIFACT_DOMAIN, CRYPTO_RELEASE, CRYPTO_SUITE } from "./profile.js";
import {
  initGenCypherWasm,
  GenCypherVaultWasm,
  MaterialUsage,
} from "@ogen-technologies/gen-cypher/wasm";
import {
  verifyPackage,
  PACKAGE_LIMIT,
  ENVELOPE_LIMIT,
} from "../../core/catalog/package.js";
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
  engine.suiteId !== CRYPTO_SUITE ||
  manifest.packageVersion !== CRYPTO_RELEASE ||
  manifest.suiteId !== CRYPTO_SUITE ||
  manifest.abi !== 3
)
  throw new Error("crypto_profile_mismatch");
const vault = new GenCypherVaultWasm();
const path = String(workerData.keyPath);
const metadata = await stat(path);
if (!metadata.isFile() || metadata.size !== 64 || (metadata.mode & 0o077) !== 0)
  throw new Error("store_key_permissions");
const root = await readFile(path);
const material = vault.importSecret(MaterialUsage.KdfSecret, root);
root.fill(0);
const key = vault.hkdfSha3_512(
  [material],
  new Uint8Array(),
  new TextEncoder().encode(ARTIFACT_DOMAIN),
  MaterialUsage.XgenK512,
);
vault.destroyHandle(material);
parentPort!.on(
  "message",
  (job: {
    id: number;
    operation: string;
    bytes: Uint8Array;
    context: string;
  }) => {
    try {
      if (
        job.bytes.length >
          (job.operation === "open" ? ENVELOPE_LIMIT : PACKAGE_LIMIT) ||
        !Number.isSafeInteger(job.id)
      )
        throw new Error("crypto_limit");
      let result: unknown;
      if (job.operation === "verify")
        result = verifyPackage(job.bytes, (key, message, signature, context) =>
          vault.verify(key, message, signature, context),
        );
      else {
        if (!/^[a-f0-9]{64}$/.test(job.context))
          throw new Error("crypto_context");
        const cipher = vault.openCipher(key);
        const aad = new TextEncoder().encode(
          `${ARTIFACT_DOMAIN}:${job.context}`,
        );
        try {
          if (job.operation === "seal")
            result = cipher.encodeFile(job.bytes, {
              aad,
              chunkSize: 2048,
              maxOutputBytes: ENVELOPE_LIMIT,
            });
          else if (job.operation === "open")
            result = cipher.decodeFile(job.bytes, {
              aad,
              maxOutputBytes: PACKAGE_LIMIT,
            });
          else throw new Error("crypto_operation");
        } finally {
          cipher.destroy();
        }
      }
      parentPort!.postMessage({ id: job.id, result });
    } catch (error) {
      const reason = error instanceof Error ? error.message : "";
      const safe =
        /^(package_(invalid|noncanonical|signature_invalid)|elf_invalid|crypto_(limit|context|operation))$/.test(
          reason,
        )
          ? reason
          : error &&
              typeof error === "object" &&
              "code" in error &&
              /^E_[A-Z_]+$/.test(String(error.code))
            ? String(error.code)
            : "primitive";
      parentPort!.postMessage({
        id: job.id,
        error: `crypto_rejected_${job.operation}_${safe}`,
      });
    } finally {
      job.bytes.fill(0);
    }
  },
);
parentPort!.postMessage({ ready: true });
