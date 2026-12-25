import Gen, { errorResponse } from "@ogen-technologies/gen-node";
import { routeAuthority, currentAuthority } from "../../../services/authority";
import { StoreError } from "../../../services/errors";
const artifact = { type: "string" as const, pattern: "^[a-f0-9]{64}$" };
Gen.createRouteController<"POST", { body: Record<string, never> }, object>(
  "POST",
  {
    path: { url: "/session" },
    contract: {
      operationId: "store.reviews.session",
      exposure: "admin",
      requestBodyPolicy: { mode: "json", maxBytes: 2048 },
      auth: "admin",
      request: { body: { type: "object", additionalProperties: false } },
      timeoutMs: 5000,
    },
    controller: async ({ gen, request, response }) => {
      try {
        const { readVerifiedAdminRouteActor } =
          await import("@ogen-technologies/gen-node/admin-auth");
        const actor = readVerifiedAdminRouteActor(request);
        const flags = (await gen.roles.service.resolveUserFlags(actor, {
          application: "global",
        })) as {
          security?: { superAdmin?: boolean };
          store?: {
            reviews?: { read?: boolean; approve?: boolean; reject?: boolean };
            publishers?: { manage?: boolean };
          };
        };
        const superAdmin = flags.security?.superAdmin === true;
        return response.exec({
          actor,
          canRead: superAdmin || flags.store?.reviews?.read === true,
          canApprove: superAdmin || flags.store?.reviews?.approve === true,
          canReject: superAdmin || flags.store?.reviews?.reject === true,
          canManagePublishers:
            superAdmin || flags.store?.publishers?.manage === true,
        });
      } catch (error) {
        return errorResponse({
          request,
          response,
          error: StoreError.normalize(error, "review_session"),
        });
      }
    },
  },
);
Gen.createRouteController<
  "POST",
  { body: { after?: string; state?: string } },
  object
>("POST", {
  path: { url: "/query" },
  contract: {
    operationId: "store.reviews.query",
    exposure: "admin",
    requestBodyPolicy: { mode: "json", maxBytes: 2048 },
    auth: "admin",
    capabilities: ["store.reviews.read"],
    request: {
      body: {
        type: "object",
        additionalProperties: false,
        properties: {
          after: artifact,
          state: {
            type: "string",
            enum: ["pending", "approved", "rejected", "withdrawn"],
          },
        },
      },
    },
    timeoutMs: 5000,
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.reviews.service.query(
          request.body.after ?? "",
          request.body.state,
          routeAuthority(request, "reviews-read"),
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: StoreError.normalize(error, "review_query"),
      });
    }
  },
});
Gen.createRouteController<"POST", { body: { artifact: string } }, object>(
  "POST",
  {
    path: { url: "/detail" },
    contract: {
      operationId: "store.reviews.detail",
      exposure: "admin",
      requestBodyPolicy: { mode: "json", maxBytes: 2048 },
      auth: "admin",
      capabilities: ["store.reviews.read"],
      request: {
        body: {
          type: "object",
          required: ["artifact"],
          additionalProperties: false,
          properties: { artifact },
        },
      },
      timeoutMs: 5000,
    },
    controller: async ({ gen, request, response }) => {
      try {
        return response.exec(
          await gen.reviews.service.detail(
            request.body.artifact,
            routeAuthority(request, "reviews-read"),
          ),
        );
      } catch (error) {
        return errorResponse({
          request,
          response,
          error: StoreError.normalize(error, "review_detail"),
        });
      }
    },
  },
);
Gen.createRouteController<"POST", { body: { artifacts: string[] } }, object>(
  "POST",
  {
    path: { url: "/submit" },
    contract: {
      operationId: "store.reviews.submit",
      exposure: "admin",
      requestBodyPolicy: { mode: "json", maxBytes: 2048 },
      auth: "admin",
      capabilities: ["store.releases.stage"],
      request: {
        body: {
          type: "object",
          required: ["artifacts"],
          additionalProperties: false,
          properties: {
            artifacts: {
              type: "array",
              minItems: 1,
              maxItems: 2,
              items: artifact,
            },
          },
        },
      },
      timeoutMs: 125000,
    },
    controller: async ({ gen, request, response }) => {
      try {
        return response.exec(
          await gen.reviews.service.submit(
            request.body.artifacts,
            routeAuthority(request, "releases-stage"),
          ),
        );
      } catch (error) {
        return errorResponse({
          request,
          response,
          error: StoreError.normalize(error, "review_submit"),
        });
      }
    },
  },
);
Gen.createRouteController<
  "POST",
  {
    body: {
      artifact: string;
      revision: number;
      decision: "approve" | "reject";
      reason: string;
    };
  },
  object
>("POST", {
  path: { url: "/decide" },
  contract: {
    operationId: "store.reviews.decide",
    exposure: "admin",
    requestBodyPolicy: { mode: "json", maxBytes: 2048 },
    auth: "admin",
    capabilities: ["store.reviews.read"],
    request: {
      body: {
        type: "object",
        required: ["artifact", "revision", "decision", "reason"],
        additionalProperties: false,
        properties: {
          artifact,
          revision: { type: "integer", minimum: 1 },
          decision: { type: "string", enum: ["approve", "reject"] },
          reason: { type: "string", minLength: 1, maxLength: 512 },
        },
      },
    },
    timeoutMs: 125000,
  },
  controller: async ({ gen, request, response }) => {
    try {
      const b = request.body;
      return response.exec(
        await gen.reviews.service.decide(
          b.artifact,
          b.revision,
          b.decision,
          b.reason,
          await currentAuthority(
            request,
            b.decision === "approve" ? "reviews-approve" : "reviews-reject",
          ),
          () =>
            currentAuthority(
              request,
              b.decision === "approve" ? "reviews-approve" : "reviews-reject",
            ),
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: StoreError.normalize(error, "review_decide"),
      });
    }
  },
});

Gen.createRouteController<"POST", { body: { after?: string } }, object>(
  "POST",
  {
    path: { url: "/migrate" },
    contract: {
      operationId: "store.reviews.migrate",
      exposure: "admin",
      requestBodyPolicy: { mode: "json", maxBytes: 2048 },
      auth: "admin",
      capabilities: ["store.releases.migrate"],
      request: {
        body: {
          type: "object",
          additionalProperties: false,
          properties: { after: artifact },
        },
      },
      timeoutMs: 125000,
    },
    controller: async ({ gen, request, response }) => {
      try {
        return response.exec(
          await gen.reviews.service.migrate(
            request.body.after ?? "",
            routeAuthority(request, "releases-migrate"),
            () => gen.legacy.service.batch(request.body.after ?? ""),
          ),
        );
      } catch (error) {
        return errorResponse({
          request,
          response,
          error: StoreError.normalize(error, "review_migrate"),
        });
      }
    },
  },
);
