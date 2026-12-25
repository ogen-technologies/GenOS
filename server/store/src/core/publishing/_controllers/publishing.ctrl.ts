import Gen, {
  type GenRuntime,
  type TGenJsonSchema,
} from "@ogen-technologies/gen-node";
import { errorResponse } from "@ogen-technologies/gen-node";
import { StoreError } from "../../../services/errors";
import { cloudPublishingClient } from "../publishing.client";
import {
  publisherAuthority,
  verifyPublisherBearer,
} from "../publishing.authority";
const hex: TGenJsonSchema = { type: "string", pattern: "^[a-f0-9]{64}$" };
const schema = (
  properties: Record<string, TGenJsonSchema>,
): TGenJsonSchema => ({
  type: "object",
  additionalProperties: false,
  required: Object.keys(properties),
  properties,
});
function post<B extends object>(
  path: string,
  body: TGenJsonSchema,
  run: (gen: GenRuntime, request: { body: B }) => Promise<unknown>,
  maxBytes = 2048,
) {
  Gen.createRouteController<
    "POST",
    { body: B & Record<string, string | number | boolean | object> },
    unknown
  >("POST", {
    path: { url: path },
    contract: {
      operationId: `store.publishing.${path.slice(1)}`,
      exposure: "public",
      auth: "bearer",
      verifyBearer: ({ token, request, gen }) =>
        verifyPublisherBearer(request, token, cloudPublishingClient(gen)),
      requestBodyPolicy: { mode: "json", maxBytes },
      request: { body },
      timeoutMs: maxBytes > 2048 ? 125000 : 10000,
    },
    controller: async ({ gen, request, response }) => {
      try {
        return response.exec(await run(gen, request));
      } catch (error) {
        return errorResponse({
          request,
          response,
          error: StoreError.normalize(error, "publishing"),
        });
      }
    },
  });
}
post<{ operationId: string }>(
  "/enroll",
  schema({ operationId: hex }),
  (gen, request) =>
    gen.publishing.service.enroll(
      publisherAuthority(request),
      request.body.operationId,
    ),
);
post<{ package: string }>(
  "/validate",
  schema({ package: { type: "string", maxLength: 2796204 } }),
  (gen, request) =>
    gen.publishing.service.validatePackage(
      publisherAuthority(request),
      request.body.package,
    ),
  3 * 1024 * 1024,
);
post<{ operationId: string; package: string }>(
  "/stage",
  schema({ operationId: hex, package: { type: "string", maxLength: 2796204 } }),
  (gen, request) =>
    gen.publishing.service.stagePackage(
      publisherAuthority(request),
      request.body.operationId,
      request.body.package,
    ),
  3 * 1024 * 1024,
);
post<{ operationId: string; artifacts: string[] }>(
  "/submit",
  schema({
    operationId: hex,
    artifacts: { type: "array", minItems: 1, maxItems: 2, items: hex },
  }),
  (gen, request) =>
    gen.publishing.service.submitFamily(
      publisherAuthority(request),
      request.body.operationId,
      request.body.artifacts,
    ),
);
post<{ artifact: string }>(
  "/reconcile",
  schema({ artifact: hex }),
  (gen, request) =>
    gen.publishing.service.reconcile(
      publisherAuthority(request),
      request.body.artifact,
    ),
);
post<{ artifact: string }>(
  "/candidate",
  schema({ artifact: hex }),
  (gen, request) =>
    gen.publishing.service.candidate(
      publisherAuthority(request),
      request.body.artifact,
    ),
);
post<{ operationId: string; artifact: string }>(
  "/withdraw",
  schema({ operationId: hex, artifact: hex }),
  (gen, request) =>
    gen.publishing.service.withdrawOwned(
      publisherAuthority(request),
      request.body.operationId,
      request.body.artifact,
    ),
);
