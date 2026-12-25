import Gen from "@ogen-technologies/gen-node";
import {
  CloudError,
  respondError as errorResponse,
} from "../../../services/errors";
import { routeAuthority } from "../../../services/authority";
import {
  hexSchema,
  keySchema,
  objectSchema,
  operationProperties,
} from "../../../services/route-schemas";
import type { KeyInput } from "../wallet.entity";
import type { PortableInput } from "../portable.libs";
Gen.createRouteController<"GET", { query: { operationId: string } }, unknown>(
  "GET",
  {
    path: { url: "/operation" },
    contract: {
      operationId: "cloud.wallet.operation",
      exposure: "public",
      auth: "bearer",
      verifyBearer: ({ token, request, gen }) =>
        gen.identity.service.verifyBearer(token, request),
      request: { query: objectSchema({ operationId: hexSchema }) },
    },
    controller: async ({ gen, request, response }) => {
      try {
        return response.exec(
          await gen.wallet.service.operation(
            routeAuthority(request),
            request.query.operationId,
          ),
        );
      } catch (error) {
        return errorResponse({
          request,
          response,
          error: CloudError.from(error, "operation"),
        });
      }
    },
  },
);
Gen.createRouteController<
  "POST",
  {
    body: PortableInput & {
      operationId: string;
      expectedRevision: number;
      mode: "create" | "rotate" | "rewrap" | "migrate";
    };
  },
  unknown
>("POST", {
  path: { url: "/portable" },
  contract: {
    operationId: "cloud.wallet.portable",
    exposure: "public",
    auth: "bearer",
    requestBodyPolicy: { mode: "json", maxBytes: 65536 },
    verifyBearer: ({ token, request, gen }) =>
      gen.identity.service.verifyBearer(token, request),
    request: {
      body: objectSchema(
        {
          ...operationProperties,
          mode: {
            type: "string",
            enum: ["create", "rotate", "rewrap", "migrate"],
          },
          envelope: { type: "string", minLength: 8000, maxLength: 43692 },
          label: { type: "string", minLength: 1, maxLength: 64 },
          notBefore: { type: "integer", minimum: 0 },
          expiresAt: { type: "integer", minimum: 0 },
          receivingPublic: { type: "string", minLength: 1580, maxLength: 1580 },
        },
        [
          "operationId",
          "expectedRevision",
          "mode",
          "envelope",
          "label",
          "notBefore",
          "expiresAt",
        ],
      ),
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      const b = request.body;
      return response.exec(
        await gen.wallet.service.putPortable(
          routeAuthority(request),
          b.operationId,
          b.expectedRevision,
          b.mode,
          {
            envelope: b.envelope,
            label: b.label,
            notBefore: b.notBefore,
            expiresAt: b.expiresAt,
            ...(b.receivingPublic
              ? { receivingPublic: b.receivingPublic }
              : {}),
          },
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: CloudError.from(error, "portable"),
      });
    }
  },
});
Gen.createRouteController<
  "POST",
  {
    body: {
      operationId: string;
      expectedRevision: number;
      keyId: string;
      version: number;
    };
  },
  unknown
>("POST", {
  path: { url: "/portable-envelope" },
  contract: {
    operationId: "cloud.wallet.portable-envelope",
    exposure: "public",
    auth: "bearer",
    requestBodyPolicy: { mode: "json", maxBytes: 4096 },
    verifyBearer: ({ token, request, gen }) =>
      gen.identity.service.verifyBearer(token, request),
    request: {
      body: objectSchema({
        ...operationProperties,
        keyId: hexSchema,
        version: { type: "integer", minimum: 1, maximum: 256 },
      }),
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      const b = request.body;
      return response.exec(
        await gen.wallet.service.portableEnvelope(
          routeAuthority(request),
          b.operationId,
          b.expectedRevision,
          b.keyId,
          b.version,
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: CloudError.from(error, "portable-envelope"),
      });
    }
  },
});
Gen.createRouteController<
  "GET",
  { query: { after?: string; limit?: string } },
  unknown
>("GET", {
  path: { url: "/keys" },
  contract: {
    operationId: "cloud.wallet.list",
    exposure: "public",
    auth: "bearer",
    verifyBearer: ({ token, request, gen }) =>
      gen.identity.service.verifyBearer(token, request),
    request: {
      query: objectSchema(
        {
          after: hexSchema,
          limit: { type: "string", pattern: "^(?:[1-9]|[12][0-9]|3[0-2])$" },
        },
        [],
      ),
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.wallet.service.list(
          routeAuthority(request),
          request.query.after ?? "",
          Number(request.query.limit ?? "32"),
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: CloudError.from(error, "list"),
      });
    }
  },
});
Gen.createRouteController<
  "GET",
  { query: { after?: string; limit?: string } },
  unknown
>("GET", {
  path: { url: "/audit" },
  contract: {
    operationId: "cloud.wallet.audit",
    exposure: "public",
    auth: "bearer",
    verifyBearer: ({ token, request, gen }) =>
      gen.identity.service.verifyBearer(token, request),
    request: {
      query: objectSchema(
        {
          after: { type: "string", pattern: "^[0-9]{1,16}$" },
          limit: { type: "string", pattern: "^(?:[1-9]|[12][0-9]|3[0-2])$" },
        },
        [],
      ),
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.wallet.service.audit(
          routeAuthority(request),
          Number(request.query.after ?? "0"),
          Number(request.query.limit ?? "32"),
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: CloudError.from(error, "audit"),
      });
    }
  },
});
Gen.createRouteController<
  "POST",
  { body: { operationId: string; expectedRevision: number; key: KeyInput } },
  unknown
>("POST", {
  path: { url: "/keys" },
  contract: {
    operationId: "cloud.wallet.put",
    exposure: "public",
    requestBodyPolicy: { mode: "json", maxBytes: 262144 },
    auth: "bearer",
    verifyBearer: ({ token, request, gen }) =>
      gen.identity.service.verifyBearer(token, request),
    request: { body: objectSchema({ ...operationProperties, key: keySchema }) },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.wallet.service.put(
          routeAuthority(request),
          request.body.operationId,
          request.body.expectedRevision,
          request.body.key,
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: CloudError.from(error, "put"),
      });
    }
  },
});
Gen.createRouteController<
  "POST",
  { body: { operationId: string; expectedRevision: number; key: KeyInput } },
  unknown
>("POST", {
  path: { url: "/rotate" },
  contract: {
    operationId: "cloud.wallet.rotate",
    exposure: "public",
    requestBodyPolicy: { mode: "json", maxBytes: 262144 },
    auth: "bearer",
    verifyBearer: ({ token, request, gen }) =>
      gen.identity.service.verifyBearer(token, request),
    request: { body: objectSchema({ ...operationProperties, key: keySchema }) },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.wallet.service.rotate(
          routeAuthority(request),
          request.body.operationId,
          request.body.expectedRevision,
          request.body.key,
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: CloudError.from(error, "rotate"),
      });
    }
  },
});
Gen.createRouteController<
  "POST",
  {
    body: {
      operationId: string;
      expectedRevision: number;
      keyId: string;
      reason: string;
    };
  },
  unknown
>("POST", {
  path: { url: "/revoke" },
  contract: {
    operationId: "cloud.wallet.revoke",
    exposure: "public",
    requestBodyPolicy: { mode: "json", maxBytes: 262144 },
    auth: "bearer",
    verifyBearer: ({ token, request, gen }) =>
      gen.identity.service.verifyBearer(token, request),
    request: {
      body: objectSchema({
        ...operationProperties,
        keyId: hexSchema,
        reason: { type: "string", minLength: 1, maxLength: 160 },
      }),
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.wallet.service.revoke(
          routeAuthority(request),
          request.body.operationId,
          request.body.expectedRevision,
          request.body.keyId,
          request.body.reason,
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: CloudError.from(error, "revoke"),
      });
    }
  },
});
Gen.createRouteController<
  "POST",
  {
    body: {
      operationId: string;
      expectedRevision: number;
      keyId: string;
      version: number;
    };
  },
  unknown
>("POST", {
  path: { url: "/envelope" },
  contract: {
    operationId: "cloud.wallet.envelope",
    exposure: "public",
    requestBodyPolicy: { mode: "json", maxBytes: 262144 },
    auth: "bearer",
    verifyBearer: ({ token, request, gen }) =>
      gen.identity.service.verifyBearer(token, request),
    request: {
      body: objectSchema({
        ...operationProperties,
        keyId: hexSchema,
        version: { type: "integer", minimum: 1, maximum: 256 },
      }),
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.wallet.service.exportEnvelope(
          routeAuthority(request),
          request.body.operationId,
          request.body.expectedRevision,
          request.body.keyId,
          request.body.version,
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: CloudError.from(error, "envelope"),
      });
    }
  },
});
Gen.createRouteController<
  "POST",
  { body: { operationId: string; expectedRevision: number; key: KeyInput } },
  unknown
>("POST", {
  path: { url: "/rewrap" },
  contract: {
    operationId: "cloud.wallet.rewrap",
    exposure: "public",
    requestBodyPolicy: { mode: "json", maxBytes: 262144 },
    auth: "bearer",
    verifyBearer: ({ token, request, gen }) =>
      gen.identity.service.verifyBearer(token, request),
    request: { body: objectSchema({ ...operationProperties, key: keySchema }) },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.wallet.service.rewrap(
          routeAuthority(request),
          request.body.operationId,
          request.body.expectedRevision,
          request.body.key,
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: CloudError.from(error, "rewrap"),
      });
    }
  },
});
Gen.createRouteController<
  "GET",
  { query: { keyId: string; after?: string; limit?: string } },
  unknown
>("GET", {
  path: { url: "/versions" },
  contract: {
    operationId: "cloud.wallet.versions",
    exposure: "public",
    auth: "bearer",
    verifyBearer: ({ token, request, gen }) =>
      gen.identity.service.verifyBearer(token, request),
    request: {
      query: objectSchema(
        {
          keyId: hexSchema,
          after: { type: "string", pattern: "^[0-9]{1,3}$" },
          limit: { type: "string", pattern: "^(?:[1-9]|[12][0-9]|3[0-2])$" },
        },
        ["keyId"],
      ),
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.wallet.service.versions(
          routeAuthority(request),
          request.query.keyId,
          Number(request.query.after ?? "0"),
          Number(request.query.limit ?? "16"),
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: CloudError.from(error, "versions"),
      });
    }
  },
});
