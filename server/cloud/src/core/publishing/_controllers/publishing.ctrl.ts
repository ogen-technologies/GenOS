import Gen, { type GenRuntime } from "@ogen-technologies/gen-node";
import { CloudError, respondError } from "../../../services/errors";
import { routeAuthority } from "../../../services/authority";
import { hexSchema, objectSchema } from "../../../services/route-schemas";
import {
  OPERATIONS,
  settings,
  type KeyInput,
  type GrantInput,
  type Operation,
} from "../publishing.entity";
import { storeCaller } from "../publishing.authority";
const integer = {
  type: "integer" as const,
  minimum: 1,
  maximum: Number.MAX_SAFE_INTEGER,
};
const operations = {
  type: "array" as const,
  minItems: 1,
  maxItems: 5,
  items: { type: "string" as const, enum: [...OPERATIONS] },
};
function user<B extends object>(
  path: string,
  schema: ReturnType<typeof objectSchema>,
  run: (gen: GenRuntime, request: { body: B }) => Promise<unknown>,
) {
  Gen.createRouteController<
    "POST",
    { body: B & Record<string, string | number | boolean | object> },
    unknown
  >("POST", {
    path: { url: path },
    contract: {
      operationId: `cloud.publishing.${path.slice(1).replaceAll("/", ".")}`,
      exposure: "public",
      auth: "bearer",
      verifyBearer: ({ token, request, gen }) =>
        gen.identity.service.verifyBearer(token, request),
      requestBodyPolicy: { mode: "json", maxBytes: 16384 },
      request: { body: schema },
      timeoutMs: 10000,
    },
    controller: async ({ gen, request, response }) => {
      try {
        return response.exec(await run(gen, request));
      } catch (error) {
        return respondError({
          request,
          response,
          error: CloudError.from(error, "publishing"),
        });
      }
    },
  });
}
user<KeyInput>(
  "/key/challenge",
  objectSchema({
    keyId: hexSchema,
    keyVersion: integer,
    publicKey: { type: "string", minLength: 2604, maxLength: 2604 },
    label: { type: "string", minLength: 1, maxLength: 64 },
    operationId: hexSchema,
  }),
  (gen, request) =>
    gen.publishing.service.keyChallenge(routeAuthority(request), request.body),
);
user<{ challengeId: string; signature: string }>(
  "/key/complete",
  objectSchema({
    challengeId: hexSchema,
    signature: { type: "string", minLength: 4412, maxLength: 4412 },
  }),
  (gen, request) =>
    gen.publishing.service.keyComplete(
      routeAuthority(request),
      request.body.challengeId,
      request.body.signature,
    ),
);
user<GrantInput>(
  "/grant",
  objectSchema({
    token: hexSchema,
    publisher: hexSchema,
    keyVersion: integer,
    expiresAt: integer,
    operations,
  }),
  (gen, request) =>
    gen.publishing.service.issue(routeAuthority(request), request.body),
);
user<Record<string, never>>("/grants", objectSchema({}), (gen, request) =>
  gen.publishing.service.list(routeAuthority(request)),
);
user<{ grantId: string; epoch: number }>(
  "/revoke",
  objectSchema({ grantId: hexSchema, epoch: integer }),
  (gen, request) =>
    gen.publishing.service.revoke(
      routeAuthority(request),
      request.body.grantId,
      request.body.epoch,
    ),
);
function internal<B extends object>(
  path: string,
  schema: ReturnType<typeof objectSchema>,
  run: (gen: GenRuntime, request: { body: B }) => Promise<unknown>,
) {
  Gen.createRouteController<
    "POST",
    { body: B & Record<string, string | number | boolean | object> },
    unknown
  >("POST", {
    path: { url: path },
    contract: {
      operationId: `cloud.publishing.${path.slice(1)}`,
      exposure: "internal",
      auth: "anonymous",
      requestBodyPolicy: { mode: "json", maxBytes: 4096 },
      request: { body: schema },
      timeoutMs: 5000,
    },
    controller: async ({ gen, request, response }) => {
      try {
        return response.exec(await run(gen, request));
      } catch (error) {
        return respondError({
          request,
          response,
          error: CloudError.from(error, "publishing"),
        });
      }
    },
  });
}
const common = {
  token: hexSchema,
  audience: { type: "string" as const, maxLength: 253 },
};
internal<{ token: string; audience: string }>(
  "/introspect",
  objectSchema(common),
  (gen, request) =>
    gen.publishing.service.introspect(
      request.body.token,
      request.body.audience,
      storeCaller(request, settings().callers),
    ),
);
internal<{
  token: string;
  audience: string;
  operationId: string;
  operation: Operation;
  digest: string;
}>(
  "/admit",
  objectSchema({
    ...common,
    operationId: hexSchema,
    operation: { type: "string", enum: [...OPERATIONS] },
    digest: hexSchema,
  }),
  (gen, request) =>
    gen.publishing.service.admit(
      request.body.token,
      request.body.audience,
      request.body.operationId,
      request.body.operation,
      request.body.digest,
      storeCaller(request, settings().callers),
    ),
);
