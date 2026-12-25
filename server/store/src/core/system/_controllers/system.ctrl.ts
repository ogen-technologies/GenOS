import Gen, { errorResponse } from "@ogen-technologies/gen-node";
import { pipeline } from "node:stream/promises";
import { StoreError } from "../../../services/errors";
import { routeAuthority } from "../../../services/authority";
import type { Bundle } from "../system.entity";
const target = {
  type: "string" as const,
  pattern:
    "^(experimental|candidate|stable)/[a-z0-9][a-z0-9_-]{0,63}/[a-z0-9][a-z0-9._-]{0,95}$",
};
const digest = { type: "string" as const, pattern: "^[a-f0-9]{64}$" };
Gen.createRouteController<"POST", { body: { chunk: string } }, object>("POST", {
  path: { url: "/v1/chunks" },
  contract: {
    operationId: "system.chunks.upload",
    exposure: "admin",
    auth: "admin",
    capabilities: ["system.releases.publish"],
    timeoutMs: 15000,
    requestBodyPolicy: { mode: "json", maxBytes: 1500000 },
    request: {
      body: {
        type: "object",
        required: ["chunk"],
        additionalProperties: false,
        properties: {
          chunk: { type: "string", minLength: 4, maxLength: 1398104 },
        },
      },
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.system.service.upload(
          request.body.chunk,
          routeAuthority(request, "system-publish"),
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: StoreError.normalize(error, "system_upload"),
      });
    }
  },
});
for (const operation of ["publish", "promote"] as const) {
  Gen.createRouteController<
    "POST",
    { body: { bundle: Bundle; chunks: string[] } },
    object
  >("POST", {
    path: { url: `/v1/${operation}` },
    contract: {
      operationId: `system.releases.${operation}`,
      exposure: "admin",
      auth: "admin",
      capabilities: [`system.releases.${operation}`],
      timeoutMs: 125000,
      requestBodyPolicy: { mode: "json", maxBytes: 600000 },
      request: {
        body: {
          type: "object",
          required: ["bundle", "chunks"],
          additionalProperties: false,
          properties: {
            bundle: {
              type: "object",
              required: ["target", "timestamp", "snapshot", "targets"],
              additionalProperties: false,
              properties: {
                target,
                timestamp: { type: "object" },
                snapshot: { type: "object" },
                targets: { type: "object" },
              },
            },
            chunks: {
              type: "array",
              minItems: 1,
              maxItems: 128,
              items: digest,
            },
          },
        },
      },
    },
    controller: async ({ gen, request, response }) => {
      try {
        return response.exec(
          await gen.system.service.publish(
            request.body.bundle,
            request.body.chunks,
            routeAuthority(
              request,
              operation === "publish" ? "system-publish" : "system-promote",
            ),
            operation === "promote",
          ),
        );
      } catch (error) {
        return errorResponse({
          request,
          response,
          error: StoreError.normalize(error, "system_publish"),
        });
      }
    },
  });
}
Gen.createRouteController<"POST", { body: { target: string } }, object>(
  "POST",
  {
    path: { url: "/v1/withdraw" },
    contract: {
      operationId: "system.releases.withdraw",
      exposure: "admin",
      auth: "admin",
      capabilities: ["system.releases.withdraw"],
      timeoutMs: 10000,
      request: {
        body: {
          type: "object",
          required: ["target"],
          additionalProperties: false,
          properties: { target },
        },
      },
    },
    controller: async ({ gen, request, response }) => {
      try {
        return response.exec(
          await gen.system.service.withdraw(
            request.body.target,
            routeAuthority(request, "system-withdraw"),
          ),
        );
      } catch (error) {
        return errorResponse({
          request,
          response,
          error: StoreError.normalize(error, "system_withdraw"),
        });
      }
    },
  },
);
Gen.createRouteController<
  "GET",
  { query: { target: string; role: string; version?: string } },
  Buffer
>("GET", {
  path: { url: "/v1/metadata" },
  contract: {
    operationId: "system.metadata.download",
    exposure: "public",
    auth: "anonymous",
    timeoutMs: 10000,
    request: {
      query: {
        type: "object",
        required: ["target", "role"],
        additionalProperties: false,
        properties: {
          target,
          role: {
            type: "string",
            enum: ["root", "timestamp", "snapshot", "targets"],
          },
          version: { type: "string", pattern: "^[1-9][0-9]{0,15}$" },
        },
      },
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      const bytes = await gen.system.service.metadata(
        request.query.target,
        request.query.role,
        request.query.version,
      );
      response.setHeader("Content-Type", "application/json");
      response.setHeader("Content-Length", bytes.length);
      response.setHeader("Cache-Control", "no-store");
      return response.send(bytes);
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: StoreError.normalize(error, "system_metadata"),
      });
    }
  },
});
Gen.createRouteController<
  "GET",
  { query: { target: string; artifact: string } },
  Buffer
>("GET", {
  path: { url: "/v1/artifact" },
  contract: {
    operationId: "system.artifact.download",
    exposure: "public",
    auth: "anonymous",
    timeoutMs: 125000,
    request: {
      query: {
        type: "object",
        required: ["target", "artifact"],
        additionalProperties: false,
        properties: { target, artifact: digest },
      },
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      const download = await gen.system.service.download(
        request.query.target,
        request.query.artifact,
        String(request.headers.range ?? ""),
      );
      response.status(206);
      response.setHeader("Content-Type", "application/vnd.ogen.system-image");
      response.setHeader("Content-Length", download.end - download.start + 1);
      response.setHeader(
        "Content-Range",
        `bytes ${download.start}-${download.end}/${download.total}`,
      );
      response.setHeader("Accept-Ranges", "bytes");
      response.setHeader("X-Content-Type-Options", "nosniff");
      await pipeline(download.stream, response);
      return response;
    } catch (error) {
      if (response.headersSent) {
        response.destroy();
        return response;
      }
      return errorResponse({
        request,
        response,
        error: StoreError.normalize(error, "system_download"),
      });
    }
  },
});
