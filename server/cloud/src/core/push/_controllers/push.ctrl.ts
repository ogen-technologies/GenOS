import Gen from "@ogen-technologies/gen-node";
import {
  CloudError,
  respondError as errorResponse,
} from "../../../services/errors";
import { routeAuthority } from "../../../services/authority";
import { hexSchema, objectSchema } from "../../../services/route-schemas";
import type { Registration, Publication } from "../push.entity";
Gen.createRouteController<"POST", { body: Registration }, unknown>("POST", {
  path: { url: "/receivers" },
  contract: {
    operationId: "cloud.push.register",
    exposure: "public",
    auth: "bearer",
    requestBodyPolicy: { mode: "json", maxBytes: 16384 },
    verifyBearer: ({ token, request, gen }) =>
      gen.identity.service.verifyBearer(token, request),
    request: {
      body: objectSchema({
        scope: hexSchema,
        keyId: hexSchema,
        publicKey: { type: "string", minLength: 1580, maxLength: 1580 },
        subscriptions: {
          type: "array",
          maxItems: 16,
          items: objectSchema({
            application: hexSchema,
            channel: { type: "integer", minimum: 1, maximum: 65535 },
            generation: { type: "string", pattern: "^[1-9][0-9]{0,16}$" },
          }),
        },
      }),
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.push.service.registerReceiver(
          routeAuthority(request),
          request.body,
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: CloudError.from(error, "push_register"),
      });
    }
  },
});
Gen.createRouteController<"POST", { body: { receiverId: string } }, unknown>(
  "POST",
  {
    path: { url: "/revoke" },
    contract: {
      operationId: "cloud.push.revoke",
      exposure: "public",
      auth: "bearer",
      requestBodyPolicy: { mode: "json", maxBytes: 1024 },
      verifyBearer: ({ token, request, gen }) =>
        gen.identity.service.verifyBearer(token, request),
      request: { body: objectSchema({ receiverId: hexSchema }) },
    },
    controller: async ({ gen, request, response }) => {
      try {
        return response.exec(
          await gen.push.service.revokeReceiver(
            routeAuthority(request),
            request.body.receiverId,
          ),
        );
      } catch (error) {
        return errorResponse({
          request,
          response,
          error: CloudError.from(error, "push_revoke"),
        });
      }
    },
  },
);
Gen.createRouteController<"POST", { body: Publication }, unknown>("POST", {
  path: { url: "/publish" },
  contract: {
    operationId: "cloud.push.publish",
    exposure: "public",
    auth: "anonymous",
    requestBodyPolicy: { mode: "json", maxBytes: 16384 },
    request: {
      body: objectSchema({
        receiverId: hexSchema,
        application: hexSchema,
        channel: { type: "integer", minimum: 1, maximum: 65535 },
        generation: { type: "string", pattern: "^[1-9][0-9]{0,16}$" },
        publisherSequence: { type: "string", pattern: "^[1-9][0-9]{0,19}$" },
        deliveryId: hexSchema,
        expiresAt: { type: "integer", minimum: 1 },
        keyId: hexSchema,
        sealed: { type: "string", minLength: 1560, maxLength: 10656 },
        signature: { type: "string", minLength: 4412, maxLength: 4412 },
      }),
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.push.service.publishEnvelope(request.body),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: CloudError.from(error, "push_publish"),
      });
    }
  },
});
