import { EntityCore } from "@ogen-technologies/gen-node/entity";
import { address, base64, digest, hex } from "../../services/validation";
import { CloudError } from "../../services/errors";
export type Purpose = "register" | "login";
export type ChallengeInput = {
  purpose: Purpose;
  address: string;
  deviceId: string;
  operationId: string;
  publicKey: string;
};
export type Challenge = ChallengeInput & {
  challengeId: string;
  nonce: string;
  expiresAt: number;
  audience: string;
  publicKeyDigest: string;
};
export class IdentityEntity extends EntityCore {
  static input(input: ChallengeInput): ChallengeInput {
    if (input.purpose !== "register" && input.purpose !== "login")
      throw new CloudError("cloud_purpose_invalid");
    base64(input.publicKey, 1952, 1952);
    return {
      purpose: input.purpose,
      address: address(input.address),
      deviceId: hex(input.deviceId),
      operationId: hex(input.operationId),
      publicKey: input.publicKey,
    };
  }
  static message(value: Challenge): Buffer {
    return Buffer.from(
      [
        "OGEN-CLOUD-AUTH-1",
        value.audience,
        value.purpose,
        value.address,
        value.deviceId,
        value.publicKeyDigest,
        value.operationId,
        value.challengeId,
        value.nonce,
        String(value.expiresAt),
      ].join("\n"),
    );
  }
  static publicKeyDigest(key: string): string {
    return digest(base64(key, 1952, 1952));
  }
}
