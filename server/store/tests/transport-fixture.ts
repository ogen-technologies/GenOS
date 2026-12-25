// Disposable integration fixture: real HTTPS, signed package and encrypted
// artifact service. Mongo/Redis/Admin deployment is tested separately.
import { createServer } from "node:https";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { StoreCrypto } from "../src/services/crypto/crypto";
import { ArtifactStore } from "../src/services/artifacts/artifacts";
import { deriveCompatibility } from "../src/core/catalog/compatibility";
async function main() {
  const directory = process.argv[2]!;
  const port = Number(process.argv[3]);
  const crypto = new StoreCrypto(path.join(directory, "store.key"));
  const bytes = await readFile(path.join(directory, "counter.ogenapp"));
  const release = await crypto.verify(bytes);
  const objects = new ArtifactStore(path.join(directory, "objects"), crypto);
  await objects.put(bytes, release.artifact);
  const server = createServer(
    {
      key: await readFile(path.join(directory, "server.key")),
      cert: await readFile(path.join(directory, "server.pem")),
      minVersion: "TLSv1.3",
      maxVersion: "TLSv1.3",
      ecdhCurve: "prime256v1",
      ciphers: "TLS_AES_128_GCM_SHA256",
    },
    async (request, response) => {
      try {
        let body: Buffer;
        let content: string;
        const url = new URL(request.url ?? "/", "https://store.ogen.test");
        // The OS now sends its public ISA/viewport selectors. Routing matches
        // the pathname just like the production controller, not the raw URL.
        if (url.pathname === "/catalog/v1") {
          body = Buffer.from(
            JSON.stringify({
              version: 1,
              items: [
                {
                  ...release,
                  name: release.manifest.name,
                  description: release.manifest.description,
                  version: release.manifest.version,
                  compatibility: deriveCompatibility(release.manifest),
                },
              ],
              next: null,
            }),
          );
          content = "application/json";
        } else if (
          request.url === `/catalog/artifact?artifact=${release.artifact}`
        ) {
          body = await objects.get(release.artifact);
          content = "application/vnd.ogen.application";
        } else {
          response.writeHead(404, { "Content-Length": 0 });
          response.end();
          return;
        }
        response.writeHead(200, {
          "Content-Type": content,
          "Content-Length": body.length,
          Connection: "close",
        });
        response.end(body);
      } catch {
        response.writeHead(503, { "Content-Length": 0 });
        response.end();
      }
    },
  );
  server.on("tlsClientError", () => {});
  server.listen(port, "127.0.0.1", () => console.log("TLS_FIXTURE_READY"));
  process.once("SIGTERM", () => {
    server.close();
    void crypto.close();
  });
}
main().catch(() => {
  console.error("TLS fixture startup failed");
  process.exitCode = 1;
});
