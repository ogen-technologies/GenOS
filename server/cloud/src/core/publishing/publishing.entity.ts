import { EntityCore } from "@ogen-technologies/gen-node/entity";
import { CloudError } from "../../services/errors";
import {
  base64,
  hex,
  integer,
  label,
  object,
  origin,
} from "../../services/validation";
export const PUBLISHING_CONTEXT = "ogen.store.publisher.proof.v1" as const;
export const OPERATIONS = [
  "enroll",
  "stage",
  "submit",
  "reconcile",
  "withdraw",
] as const;
export type Operation = (typeof OPERATIONS)[number];
export interface KeyInput {
  keyId: string;
  keyVersion: number;
  publicKey: string;
  label: string;
  operationId: string;
}
export interface GrantInput {
  token: string;
  publisher: string;
  keyVersion: number;
  expiresAt: number;
  operations: Operation[];
}
export interface GrantView {
  schema: "ogen.store.publisher-grant.v1";
  grantId: string;
  epoch: number;
  account: string;
  device: string;
  publisher: string;
  publicKey: string;
  label: string;
  keyId: string;
  keyVersion: number;
  audience: string;
  operations: Operation[];
  expiresAt: number;
}
export interface PublisherAdmission {
  schema: "ogen.store.publisher-admission.v1";
  permitId: string;
  epoch: number;
  operation: Operation;
  operationId: string;
  digest: string;
  admittedAt: number;
  expiresAt: number;
  grant: GrantView;
}
export function operation(value: unknown): Operation {
  if (!OPERATIONS.includes(value as Operation))
    throw new CloudError("publishing_operation_invalid");
  return value as Operation;
}
export class PublishingEntity extends EntityCore {
  static key(value: KeyInput): KeyInput {
    object(value, ["keyId", "keyVersion", "publicKey", "label", "operationId"]);
    base64(value.publicKey, 1952, 1952);
    return {
      keyId: hex(value.keyId),
      keyVersion: integer(value.keyVersion, 1),
      publicKey: value.publicKey,
      label: label(value.label),
      operationId: hex(value.operationId),
    };
  }
  static grant(value: GrantInput): GrantInput {
    object(value, [
      "token",
      "publisher",
      "keyVersion",
      "expiresAt",
      "operations",
    ]);
    if (
      !Array.isArray(value.operations) ||
      value.operations.length < 1 ||
      value.operations.length > OPERATIONS.length ||
      new Set(value.operations).size !== value.operations.length
    )
      throw new CloudError("publishing_operations_invalid");
    return {
      token: hex(value.token),
      publisher: hex(value.publisher),
      keyVersion: integer(value.keyVersion, 1),
      expiresAt: integer(value.expiresAt, 1),
      operations: value.operations.map(operation).sort(),
    };
  }
}
export function settings() {
  const audience = origin(process.env.CLOUD_STORE_PUBLIC_URL ?? "");
  const parsed: unknown = JSON.parse(process.env.CLOUD_STORE_CALLERS ?? "[]");
  if (
    !Array.isArray(parsed) ||
    parsed.length < 1 ||
    parsed.length > 32 ||
    parsed.some(
      (v) => typeof v !== "string" || !/^[a-z0-9][a-z0-9-]{0,127}$/.test(v),
    ) ||
    new Set(parsed).size !== parsed.length
  )
    throw new CloudError("publishing_store_callers_required", 503);
  return { audience, callers: parsed as string[] };
}
