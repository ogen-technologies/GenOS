import Gen, { errorResponse } from "@ogen-technologies/gen-node";
import { routeAuthority, currentAuthority } from "../../../services/authority";
import { StoreError } from "../../../services/errors";
Gen.createRouteController<
  "POST",
  { body: { publicKey: string; label: string } },
  { fingerprint: string; label: string }
>("POST", {
  path: { url: "/approve" },
  contract: {
    operationId: "store.publishers.approve",
    exposure: "admin",
    auth: "admin",
    capabilities: ["store.publishers.manage"],
    request: {
      body: {
        type: "object",
        required: ["publicKey", "label"],
        additionalProperties: false,
        properties: {
          publicKey: { type: "string", minLength: 2604, maxLength: 2604 },
          label: { type: "string", minLength: 1, maxLength: 64 },
        },
      },
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.publishers.service.approve(
          request.body.publicKey,
          request.body.label,
          await currentAuthority(request, "publishers"),
          () => currentAuthority(request, "publishers"),
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: StoreError.normalize(error, "publishers"),
      });
    }
  },
});
Gen.createRouteController<"POST", { body: { after?: string } }, object>(
  "POST",
  {
    path: { url: "/pending" },
    contract: {
      operationId: "store.publishers.pending",
      exposure: "admin",
      auth: "admin",
      capabilities: ["store.publishers.manage"],
      requestBodyPolicy: { mode: "json", maxBytes: 2048 },
      timeoutMs: 5000,
      request: {
        body: {
          type: "object",
          additionalProperties: false,
          properties: { after: { type: "string", pattern: "^[a-f0-9]{64}$" } },
        },
      },
    },
    controller: async ({ gen, request, response }) => {
      try {
        return response.exec(
          await gen.publishers.service.pending(
            request.body.after ?? "",
            routeAuthority(request, "publishers"),
          ),
        );
      } catch (error) {
        return errorResponse({
          request,
          response,
          error: StoreError.normalize(error, "publishers_pending"),
        });
      }
    },
  },
);
Gen.createRouteController<
  "POST",
  { body: { fingerprint: string } },
  { revoked: boolean }
>("POST", {
  path: { url: "/revoke" },
  contract: {
    operationId: "store.publishers.revoke",
    exposure: "admin",
    auth: "admin",
    capabilities: ["store.publishers.manage"],
    request: {
      body: {
        type: "object",
        required: ["fingerprint"],
        additionalProperties: false,
        properties: {
          fingerprint: { type: "string", pattern: "^[a-f0-9]{64}$" },
        },
      },
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.publishers.service.revoke(
          request.body.fingerprint,
          routeAuthority(request, "publishers"),
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: StoreError.normalize(error, "publishers"),
      });
    }
  },
});
