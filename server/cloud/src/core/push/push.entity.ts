import { EntityCore } from "@ogen-technologies/gen-node/entity";
import {
  base64,
  digest,
  hex,
  integer,
  object,
} from "../../services/validation";
import { CloudError } from "../../services/errors";
export const MAX_QUEUE = 128,
  TTL = 7 * 86400,
  RECEIVE_TTL = 86400,
  RENEW_AFTER = 72000;
export const ORIGIN = "https://ogen.os";
export type Subscription = {
  application: string;
  channel: number;
  generation: string;
};
export type Registration = {
  scope: string;
  keyId: string;
  publicKey: string;
  subscriptions: Subscription[];
};
export type Publication = {
  receiverId: string;
  application: string;
  channel: number;
  generation: string;
  publisherSequence: string;
  deliveryId: string;
  expiresAt: number;
  keyId: string;
  sealed: string;
  signature: string;
};
export function decimal(value: unknown, max = 0xffffffffffffffffn): string {
  if (
    typeof value !== "string" ||
    !/^[1-9][0-9]{0,19}$/.test(value) ||
    BigInt(value) > max
  )
    throw new CloudError("push_sequence_invalid");
  return value;
}
export function exact(
  value: unknown,
  keys: string[],
): asserts value is Record<string, unknown> {
  object(value, keys);
  if (Object.keys(value).length !== keys.length)
    throw new CloudError("push_fields_required");
}
export class PushEntity extends EntityCore {
  static registration(value: Registration): Registration {
    exact(value, ["scope", "keyId", "publicKey", "subscriptions"]);
    const publicKey = base64(value.publicKey, 1184, 1184);
    if (
      digest(publicKey) !== hex(value.keyId) ||
      !Array.isArray(value.subscriptions) ||
      value.subscriptions.length > 16
    )
      throw new CloudError("push_receiver_invalid");
    const subscriptions = value.subscriptions.map((s) => {
      exact(s, ["application", "channel", "generation"]);
      return {
        application: hex(s.application),
        channel: integer(s.channel, 1, 65535),
        generation: decimal(s.generation, (1n << 56n) - 1n),
      };
    });
    if (
      new Set(subscriptions.map((s) => `${s.application}:${s.channel}`))
        .size !== subscriptions.length
    )
      throw new CloudError("push_subscription_duplicate");
    return {
      scope: hex(value.scope),
      keyId: value.keyId,
      publicKey: value.publicKey,
      subscriptions,
    };
  }
  static publication(value: Publication, now: number): Publication {
    exact(value, [
      "receiverId",
      "application",
      "channel",
      "generation",
      "publisherSequence",
      "deliveryId",
      "expiresAt",
      "keyId",
      "sealed",
      "signature",
    ]);
    const sealed = base64(value.sealed, 1168, 7991);
    if (sealed.subarray(0, 8).toString("hex") !== "4f47535201000000")
      throw new CloudError("push_sealed_envelope_required");
    base64(value.signature, 3309, 3309);
    return {
      receiverId: hex(value.receiverId),
      application: hex(value.application),
      channel: integer(value.channel, 1, 65535),
      generation: decimal(value.generation, (1n << 56n) - 1n),
      publisherSequence: decimal(value.publisherSequence),
      deliveryId: hex(value.deliveryId),
      expiresAt: integer(value.expiresAt, now + 1, now + TTL),
      keyId: hex(value.keyId),
      sealed: value.sealed,
      signature: value.signature,
    };
  }
}
