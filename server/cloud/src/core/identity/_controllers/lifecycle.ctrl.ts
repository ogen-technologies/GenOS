import Gen, { type TGenJsonSchema } from "@ogen-technologies/gen-node";
import {
  CloudError,
  respondError as errorResponse,
} from "../../../services/errors";
import { routeAuthority, type Authority } from "../../../services/authority";
import { hexSchema, objectSchema } from "../../../services/route-schemas";
import type { IdentityService } from "../identity.service";
import type { DeviceProposal } from "../identity.lifecycle";
const signature: TGenJsonSchema = {
  type: "string",
  minLength: 4412,
  maxLength: 4412,
};
const deviceSchema = objectSchema({
  deviceId: hexSchema,
  publicKey: { type: "string", minLength: 2604, maxLength: 2604 },
  receivingPublic: { type: "string", minLength: 1580, maxLength: 1580 },
  label: { type: "string", minLength: 1, maxLength: 64 },
});
function post<B extends Record<string, string | number | boolean | object>>(
  path: string,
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
    path: { url: path },
    contract: {
      operationId: `cloud.identity.${path.slice(1).replaceAll("/", ".")}`,
      exposure: "public",
      auth: anonymous ? "anonymous" : "bearer",
      verifyBearer: ({ gen, request, token }) =>
        gen.identity.service.verifyBearer(token, request),
      requestBodyPolicy: { mode: "json", maxBytes: 65536 },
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
        return errorResponse({
          request,
          response,
          error: CloudError.from(error, path.slice(1)),
        });
      }
    },
  });
}
post<{ operationId: string; device: DeviceProposal }>(
  "/enrollment/challenge",
  objectSchema({ operationId: hexSchema, device: deviceSchema }),
  false,
  (s, p, b) => s.enrollmentChallenge(p!, b.operationId, b.device),
);
post<{ challengeId: string; newSignature: string; approvalSignature: string }>(
  "/enrollment/complete",
  objectSchema({
    challengeId: hexSchema,
    newSignature: signature,
    approvalSignature: signature,
  }),
  false,
  (s, p, b) =>
    s.enrollmentComplete(
      p!,
      b.challengeId,
      b.newSignature,
      b.approvalSignature,
    ),
);
post<{
  operationId: string;
  kit: string;
  verificationMessage: string;
  verificationSignature: string;
}>(
  "/recovery/install",
  objectSchema({
    operationId: hexSchema,
    kit: { type: "string", minLength: 16000, maxLength: 21848 },
    verificationMessage: { type: "string", minLength: 1, maxLength: 2732 },
    verificationSignature: signature,
  }),
  false,
  (s, p, b) =>
    s.recoveryInstall(
      p!,
      b.operationId,
      b.kit,
      b.verificationMessage,
      b.verificationSignature,
    ),
);
post<Record<string, never>>(
  "/recovery/status",
  objectSchema({}),
  false,
  (s, p) => s.recoveryStatus(p!),
);
post<{ epoch: number; kitDigest: string }>(
  "/recovery/activate",
  objectSchema({
    epoch: { type: "integer", minimum: 1, maximum: 0xffffffff },
    kitDigest: hexSchema,
  }),
  false,
  (s, p, b) => s.recoveryActivate(p!, b.epoch, b.kitDigest),
);
post<{ address: string; operationId: string; device: DeviceProposal }>(
  "/recovery/challenge",
  objectSchema({
    address: { type: "string", minLength: 1, maxLength: 86 },
    operationId: hexSchema,
    device: deviceSchema,
  }),
  true,
  (s, _p, b, ip) => s.recoveryChallenge(b.address, b.operationId, b.device, ip),
);
post<{
  challengeId: string;
  recoverySignature: string;
  deviceSignature: string;
}>(
  "/recovery/complete",
  objectSchema({
    challengeId: hexSchema,
    recoverySignature: signature,
    deviceSignature: signature,
  }),
  true,
  (s, _p, b) =>
    s.recoveryComplete(b.challengeId, b.recoverySignature, b.deviceSignature),
);
post<{ after?: string; limit?: number }>(
  "/audit",
  objectSchema(
    {
      after: { type: "string", maxLength: 96 },
      limit: { type: "integer", minimum: 1, maximum: 32 },
    },
    [],
  ),
  false,
  (s, p, b) => s.identityAudit(p!, b.after, b.limit),
);
post<{ after?: string }>(
  "/devices/page",
  objectSchema({ after: hexSchema }, []),
  false,
  (s, p, b) => s.devicesPage(p!, b.after),
);
post<{ after?: string; deviceId?: string }>(
  "/devices/keys",
  objectSchema({ after: hexSchema, deviceId: hexSchema }, []),
  false,
  (s, p, b) => s.deviceKeys(p!, b.after, b.deviceId),
);
post<{ epoch: number; kitDigest: string }>(
  "/recovery/revoke",
  objectSchema({
    epoch: { type: "integer", minimum: 1, maximum: 0xffffffff },
    kitDigest: hexSchema,
  }),
  false,
  (s, p, b) => s.recoveryRevoke(p!, b.epoch, b.kitDigest),
);
