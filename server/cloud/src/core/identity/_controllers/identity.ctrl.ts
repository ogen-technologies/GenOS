import Gen from "@ogen-technologies/gen-node";
import {
  CloudError,
  respondError as errorResponse,
} from "../../../services/errors";
import { routeAuthority } from "../../../services/authority";
import { hexSchema, objectSchema } from "../../../services/route-schemas";
import type { ChallengeInput } from "../identity.entity";
import type { SessionResult } from "../identity.service";
Gen.createRouteController<"POST", { body: ChallengeInput }, unknown>("POST", {
  path: { url: "/challenge" },
  contract: {
    operationId: "cloud.identity.challenge",
    exposure: "public",
    requestBodyPolicy: { mode: "json", maxBytes: 262144 },
    auth: "anonymous",
    request: {
      body: objectSchema({
        purpose: { type: "string", enum: ["register", "login"] },
        address: { type: "string", minLength: 1, maxLength: 86 },
        deviceId: hexSchema,
        operationId: hexSchema,
        publicKey: { type: "string", minLength: 2604, maxLength: 2604 },
      }),
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.identity.service.challenge(
          request.body,
          String((request as unknown as { ip?: string }).ip ?? ""),
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: CloudError.from(error, "challenge"),
      });
    }
  },
});
Gen.createRouteController<
  "POST",
  { body: { challengeId: string; signature: string } },
  SessionResult
>("POST", {
  path: { url: "/complete" },
  contract: {
    operationId: "cloud.identity.complete",
    exposure: "public",
    requestBodyPolicy: { mode: "json", maxBytes: 262144 },
    auth: "anonymous",
    request: {
      body: objectSchema({
        challengeId: hexSchema,
        signature: { type: "string", minLength: 4412, maxLength: 4412 },
      }),
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.identity.service.complete(
          request.body.challengeId,
          request.body.signature,
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: CloudError.from(error, "complete"),
      });
    }
  },
});
Gen.createRouteController<"GET", {}, unknown>("GET", {
  path: { url: "/devices" },
  contract: {
    operationId: "cloud.identity.devices",
    exposure: "public",
    auth: "bearer",
    verifyBearer: ({ token, request, gen }) =>
      gen.identity.service.verifyBearer(token, request),
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.identity.service.devices(routeAuthority(request)),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: CloudError.from(error, "devices"),
      });
    }
  },
});
Gen.createRouteController<
  "POST",
  { body: { deviceId: string; publicKey: string; label: string } },
  unknown
>("POST", {
  path: { url: "/devices" },
  contract: {
    operationId: "cloud.identity.enroll",
    exposure: "public",
    requestBodyPolicy: { mode: "json", maxBytes: 262144 },
    auth: "bearer",
    verifyBearer: ({ token, request, gen }) =>
      gen.identity.service.verifyBearer(token, request),
    request: {
      body: objectSchema({
        deviceId: hexSchema,
        publicKey: { type: "string", minLength: 2604, maxLength: 2604 },
        label: { type: "string", minLength: 1, maxLength: 64 },
      }),
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.identity.service.enrollDevice(
          routeAuthority(request),
          request.body.deviceId,
          request.body.publicKey,
          request.body.label,
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: CloudError.from(error, "enroll"),
      });
    }
  },
});
Gen.createRouteController<
  "POST",
  { body: { deviceId: string; expectedEpoch?: number } },
  unknown
>("POST", {
  path: { url: "/revoke" },
  contract: {
    operationId: "cloud.identity.revoke",
    exposure: "public",
    requestBodyPolicy: { mode: "json", maxBytes: 262144 },
    auth: "bearer",
    verifyBearer: ({ token, request, gen }) =>
      gen.identity.service.verifyBearer(token, request),
    request: {
      body: objectSchema(
        {
          deviceId: hexSchema,
          expectedEpoch: {
            type: "integer",
            minimum: 1,
            maximum: Number.MAX_SAFE_INTEGER,
          },
        },
        ["deviceId"],
      ),
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.identity.service.revokeDevice(
          routeAuthority(request),
          request.body.deviceId,
          request.body.expectedEpoch,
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
Gen.createRouteController<"POST", { body: Record<string, never> }, unknown>(
  "POST",
  {
    path: { url: "/logout" },
    contract: {
      operationId: "cloud.identity.logout",
      exposure: "public",
      requestBodyPolicy: { mode: "json", maxBytes: 262144 },
      auth: "bearer",
      verifyBearer: ({ token, request, gen }) =>
        gen.identity.service.verifyBearer(token, request),
    },
    controller: async ({ gen, request, response }) => {
      try {
        return response.exec(
          await gen.identity.service.logout(routeAuthority(request)),
        );
      } catch (error) {
        return errorResponse({
          request,
          response,
          error: CloudError.from(error, "logout"),
        });
      }
    },
  },
);
