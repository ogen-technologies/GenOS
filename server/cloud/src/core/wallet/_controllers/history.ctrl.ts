import Gen from "@ogen-technologies/gen-node";
import { routeAuthority } from "../../../services/authority";
import {
  CloudError,
  respondError as errorResponse,
} from "../../../services/errors";
import { objectSchema } from "../../../services/route-schemas";
Gen.createRouteController<
  "GET",
  { query: { before: string; limit?: string } },
  unknown
>("GET", {
  path: { url: "/history" },
  contract: {
    operationId: "cloud.wallet.history",
    exposure: "public",
    auth: "bearer",
    verifyBearer: ({ token, request, gen }) =>
      gen.identity.service.verifyBearer(token, request),
    request: {
      query: objectSchema(
        {
          before: { type: "string", pattern: "^[1-9][0-9]{0,15}$" },
          limit: { type: "string", pattern: "^[1-8]$" },
        },
        ["before"],
      ),
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.wallet.service.history(
          routeAuthority(request),
          Number(request.query.before),
          Number(request.query.limit ?? "8"),
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: CloudError.from(error, "history"),
      });
    }
  },
});
