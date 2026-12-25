import Gen from "@ogen-technologies/gen-node";
import path from "node:path";
import { StoreCrypto } from "./crypto/crypto";
import { ArtifactStore } from "./artifacts/artifacts";
import { mkdir, open, unlink } from "node:fs/promises";
import { randomUUID } from "node:crypto";
import { CRYPTO_PROFILE } from "./crypto/profile";
function artifactDirectory() {
  return path.resolve(
    process.env.STORE_OBJECTS_DIR ?? ".private/objects",
    CRYPTO_PROFILE,
  );
}
let store: { crypto: StoreCrypto; artifacts: ArtifactStore } | undefined;
export function getStoreServices() {
  if (store) return store;
  const key = process.env.STORE_KEY_FILE;
  if (!key) throw new Error("store_key_required");
  const directory = artifactDirectory();
  const crypto = new StoreCrypto(path.resolve(key));
  Gen.registerShutdownHook(async () => {
    await crypto.close();
  });
  store = { crypto, artifacts: new ArtifactStore(directory, crypto) };
  return store;
}
export default { store: { get: getStoreServices } };
Gen.registerHealthProbe(
  "encrypted-artifacts",
  async () => {
    try {
      const services = getStoreServices();
      await services.crypto.health();
      const directory = artifactDirectory();
      await mkdir(directory, { recursive: true, mode: 0o700 });
      const name = path.join(directory, `.readiness-${randomUUID()}`);
      const file = await open(name, "wx", 0o600);
      try {
        await file.sync();
      } finally {
        await file.close();
        await unlink(name);
      }
      return { status: "up" };
    } catch {
      return { status: "down", message: "encrypted_artifacts_unavailable" };
    }
  },
  { critical: true, startup: true },
);
