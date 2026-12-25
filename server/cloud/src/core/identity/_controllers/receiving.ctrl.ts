import Gen from "@ogen-technologies/gen-node";
import { CloudError, respondError } from "../../../services/errors";
import { routeAuthority } from "../../../services/authority";
import { hexSchema, objectSchema } from "../../../services/route-schemas";
Gen.createRouteController<
  "POST",
  {
    body: {
      operationId: string;
      receivingPublic: string;
      keyVersion: number;
      proofMessage: string;
      proofSignature: string;
    };
  },
  unknown
>("POST", {
  path: { url: "/receiving" },
  contract: {
    operationId: "cloud.identity.receiving",
    exposure: "public",
    auth: "bearer",
    verifyBearer: ({ gen, request, token }) =>
      gen.identity.service.verifyBearer(token, request),
    requestBodyPolicy: { mode: "json", maxBytes: 16384 },
    request: {
      body: objectSchema({
        operationId: hexSchema,
        receivingPublic: { type: "string", minLength: 1580, maxLength: 1580 },
        keyVersion: { type: "integer", enum: [1] },
        proofMessage: { type: "string", minLength: 1, maxLength: 2732 },
        proofSignature: { type: "string", minLength: 4412, maxLength: 4412 },
      }),
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      const body = request.body;
      return response.exec(
        await gen.identity.service.bindReceiving(
          routeAuthority(request),
          body.operationId,
          body.receivingPublic,
          body.keyVersion,
          body.proofMessage,
          body.proofSignature,
        ),
      );
    } catch (error) {
      return respondError({
        request,
        response,
        error: CloudError.from(error, "receiving"),
      });
    }
  },
});
