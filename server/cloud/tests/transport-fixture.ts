/** Disposable native-client integration fixture. Never selected by production. */
import { createServer } from "node:https";
import { readFile, writeFile } from "node:fs/promises";
import path from "node:path";
import Gen, {
  enforceRouteContract,
  type TController,
  ServiceError,
} from "@ogen-technologies/gen-node";
import RoutersFactory from "@ogen-technologies/gen-node/routers.factory";
import { IdentityService } from "../src/core/identity/identity.service";
import { WalletService } from "../src/core/wallet/wallet.service";
import { WasmVerifier } from "../src/services/crypto/verifier";
import { SqliteFixture } from "./support/repository";
import "../src/core/identity/_controllers/identity.ctrl";
import "../src/core/identity/_controllers/lifecycle.ctrl";
import "../src/core/identity/_controllers/pairing.ctrl";
import "../src/core/identity/_controllers/receiving.ctrl";
import "../src/core/wallet/_controllers/wallet.ctrl";
import "../src/core/wallet/_controllers/history.ctrl";
process.env.NODE_ENV = "production";
async function main() {
  const directory = process.argv[2];
  const port = Number(process.argv[3]);
  if (!directory || !Number.isInteger(port) || port < 1 || port > 65535)
    throw new Error("cloud_fixture_arguments");
  const databaseFile = path.join(directory, "cloud-fixture.sqlite");
  await writeFile(databaseFile, new Uint8Array(), { flag: "wx", mode: 0o600 });
  const repository = new SqliteFixture(databaseFile);
  const verifier = new WasmVerifier();
  await verifier.ready;
  // Audience is explicit, never inferred from the untrusted Host header.
  const audience =
    process.env.GEN_OS_CLOUD_FIXTURE_AUDIENCE ??
    `https://cloud.ogen.test:${port}`;
  const identity = new IdentityService(
    repository,
    verifier,
    async () => false,
    audience,
    undefined,
    "device-key",
  );
  const wallet = new WalletService(repository, undefined, verifier);
  const gen = {
    identity: { service: identity },
    wallet: { service: wallet },
    config: { security: { hideConsoleDatas: true } },
  } as unknown as typeof Gen.node;
  const server = createServer(
    {
      key: await readFile(path.join(directory, "server.key")),
      cert: await readFile(path.join(directory, "server.pem")),
      minVersion: "TLSv1.3",
      maxVersion: "TLSv1.3",
      ecdhCurve: "prime256v1",
      ciphers: "TLS_AES_128_GCM_SHA256",
    },
    async (incoming, outgoing) => {
      const send = (status: number, data: unknown) => {
        const body = Buffer.from(JSON.stringify(data));
        outgoing.writeHead(status, {
          "Content-Type": "application/json; charset=utf-8",
          "Content-Length": body.length,
          "Cache-Control": "no-store",
          Connection: "close",
        });
        outgoing.end(body);
      };
      try {
        const url = new URL(incoming.url ?? "/", audience);
        const controller = (Gen.controllers as TController[]).find(
          (c) =>
            incoming.method === c.type &&
            url.pathname === `/${c.namespace}${c.route.path.url}`,
        );
        if (!controller) {
          send(404, { code: 404, errors: [{ type: "cloud_route_not_found" }] });
          return;
        }
        let total = 0;
        const chunks: Buffer[] = [];
        for await (const chunk of incoming) {
          const bytes = Buffer.from(chunk);
          total += bytes.length;
          if (total > 262144) {
            send(413, { code: 413, errors: [{ type: "cloud_body_limit" }] });
            return;
          }
          chunks.push(bytes);
        }
        const body = total
          ? JSON.parse(Buffer.concat(chunks).toString("utf8"))
          : {};
        const errors: unknown[] = [];
        let status = 200;
        const request = {
          headers: incoming.headers,
          body,
          query: Object.fromEntries(url.searchParams),
          params: {},
          ip: incoming.socket.remoteAddress ?? "",
          originalUrl: url.pathname,
          url: url.pathname,
          error: (error: object, message: string) => {
            errors.push({ ...error, message });
            return response;
          },
        };
        const response = {
          status: (value: number) => {
            status = value;
            return response;
          },
          setHeader: (name: string, value: string) =>
            outgoing.setHeader(name, value),
          send: (data: unknown) => {
            send(status, data);
            return response;
          },
          exec: (data?: unknown) => {
            const result = data
              ? RoutersFactory.createResponse(data, {
                  hideRouterResponseTime: true,
                } as never)
              : RoutersFactory.createErrorsResponse(
                  errors as never,
                  {
                    hideRouterErrorCodes: false,
                    hideRouterResponseTime: true,
                  } as never,
                );
            send(Number((result as { code: number }).code), result);
            return response;
          },
        };
        await enforceRouteContract({ gen, controller, request });
        const invoke = controller.route.controller as unknown as (context: {
          gen: typeof gen;
          request: typeof request;
          response: typeof response;
        }) => Promise<unknown>;
        await invoke({ gen, request, response });
      } catch (error) {
        if (!outgoing.headersSent) {
          const status = error instanceof ServiceError ? error.statusCode : 400;
          send(status, {
            code: status,
            errors: [
              {
                type:
                  error instanceof ServiceError
                    ? error.code
                    : "cloud_fixture_invalid",
              },
            ],
          });
        } else outgoing.destroy();
      }
    },
  );
  server.requestTimeout = 15000;
  server.headersTimeout = 5000;
  server.maxHeadersCount = 32;
  server.on("tlsClientError", () => {});
  server.listen(port, "127.0.0.1", () =>
    console.log("CLOUD_TLS_FIXTURE_READY"),
  );
  process.once("SIGTERM", () => {
    server.close();
    server.closeAllConnections();
    void verifier.close().finally(() => repository.close());
  });
}
main().catch(() => {
  console.error("Cloud TLS fixture startup failed");
  process.exitCode = 1;
});
