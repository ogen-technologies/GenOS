import Gen, { type TGenJsonSchema } from "@ogen-technologies/gen-node";
import { CloudError, respondError } from "../../../services/errors";
import { routeAuthority, type Authority } from "../../../services/authority";
import { hexSchema, objectSchema } from "../../../services/route-schemas";
import type { IdentityService } from "../identity.service";
import type { PairingInput } from "../identity.pairing";
const signature: TGenJsonSchema = {
  type: "string",
  minLength: 4412,
  maxLength: 4412,
};
const code: TGenJsonSchema = { type: "string", pattern: "^[a-f0-9]{32}$" };
function post<B extends Record<string, string | number | boolean | object>>(
  action: string,
  schema: TGenJsonSchema,
  anonymous: boolean,
  run: (
    service: IdentityService,
    proof: Authority | undefined,
    body: B,
    transport: string,
  ) => Promise<unknown>,
) {
  Gen.createRouteController<"POST", { body: B }, unknown>("POST", {
    path: { url: `/pairing/${action}` },
    contract: {
      operationId: `cloud.identity.pairing.${action}`,
      exposure: "public",
      auth: anonymous ? "anonymous" : "bearer",
      verifyBearer: ({ gen, request, token }) =>
        gen.identity.service.verifyBearer(token, request),
      requestBodyPolicy: { mode: "json", maxBytes: 16384 },
      request: { body: schema },
    },
    controller: async ({ gen, request, response }) => {
      try {
        return response.exec(
          await run(
            gen.identity.service,
            anonymous ? undefined : routeAuthority(request),
            request.body,
            String((request as unknown as { ip?: string }).ip ?? ""),
          ),
        );
      } catch (error) {
        return respondError({
          request,
          response,
          error: CloudError.from(error, `pairing.${action}`),
        });
      }
    },
  });
}
post<PairingInput>(
  "challenge",
  objectSchema({
    operationId: hexSchema,
    ticketHash: hexSchema,
    deviceId: hexSchema,
    publicKey: { type: "string", minLength: 2604, maxLength: 2604 },
    receivingPublic: { type: "string", minLength: 1580, maxLength: 1580 },
    label: { type: "string", minLength: 1, maxLength: 64 },
    address: { type: "string", minLength: 1, maxLength: 86 },
  }),
  true,
  (s, _p, b, ip) => s.pairingChallenge(b, ip),
);
post<{ challengeId: string; signature: string; ticket: string }>(
  "propose",
  objectSchema({ challengeId: hexSchema, signature, ticket: hexSchema }),
  true,
  (s, _p, b, ip) => s.pairingPropose(b.challengeId, b.signature, b.ticket, ip),
);
post<{ code: string; operationId: string }>(
  "review",
  objectSchema({ code, operationId: hexSchema }),
  false,
  (s, p, b) => s.pairingReview(p!, b.code, b.operationId),
);
post<{ code: string; challengeId: string; signature: string }>(
  "approve",
  objectSchema({ code, challengeId: hexSchema, signature }),
  false,
  (s, p, b) => s.pairingApprove(p!, b.code, b.challengeId, b.signature),
);
post<{ ticket: string }>(
  "status",
  objectSchema({ ticket: hexSchema }),
  true,
  (s, _p, b, ip) => s.pairingStatus(b.ticket, ip),
);
post<{ ticket: string; newSignature: string }>(
  "complete",
  objectSchema({ ticket: hexSchema, newSignature: signature }),
  true,
  (s, _p, b, ip) => s.pairingComplete(b.ticket, b.newSignature, ip),
);
