import type { GenRuntime } from "@ogen-technologies/gen-node";
import { callMicroserviceEndpoint } from "@ogen-technologies/gen-node/microservices";
import { StoreError } from "../../services/errors";
import { hash } from "../catalog/package";
export const OPERATIONS = [
  "enroll",
  "stage",
  "submit",
  "reconcile",
  "withdraw",
] as const;
export type Operation = (typeof OPERATIONS)[number];
export interface PublisherGrant {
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
export interface Admission {
  schema: "ogen.store.publisher-admission.v1";
  permitId: string;
  epoch: number;
  operation: Operation;
  operationId: string;
  digest: string;
  admittedAt: number;
  expiresAt: number;
  grant: PublisherGrant;
}
export const hex = (value: unknown): string => {
  if (typeof value !== "string" || !/^[a-f0-9]{64}$/.test(value))
    throw new StoreError({
      code: "publishing_identifier_invalid",
      statusCode: 400,
    });
  return value;
};
function integer(value: unknown, min = 1): number {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < min)
    throw new StoreError({ code: "publishing_reply_invalid", statusCode: 503 });
  return value;
}
export function digest(value: unknown): string {
  return hash(Buffer.from(stable(value))).toString("hex");
}
export function stable(value: unknown): string {
  if (Array.isArray(value)) return "[" + value.map(stable).join(",") + "]";
  if (value && typeof value === "object")
    return (
      "{" +
      Object.entries(value)
        .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
        .map(([key, item]) => JSON.stringify(key) + ":" + stable(item))
        .join(",") +
      "}"
    );
  const result = JSON.stringify(value);
  if (result === undefined)
    throw new StoreError({ code: "publishing_value_invalid", statusCode: 400 });
  return result;
}
export class CloudPublishingClient {
  constructor(
    private readonly call: (path: string, body: object) => Promise<unknown>,
    readonly audience: string,
    readonly clock: () => number = () => Math.floor(Date.now() / 1000),
  ) {}
  private grant(value: unknown): PublisherGrant {
    if (
      !value ||
      typeof value !== "object" ||
      Buffer.byteLength(JSON.stringify(value)) > 16384
    )
      throw new StoreError({
        code: "publishing_reply_invalid",
        statusCode: 503,
      });
    const v = value as Record<string, unknown>,
      now = this.clock();
    if (
      v.schema !== "ogen.store.publisher-grant.v1" ||
      v.audience !== this.audience ||
      !Array.isArray(v.operations) ||
      v.operations.length < 1 ||
      v.operations.length > 5 ||
      new Set(v.operations).size !== v.operations.length ||
      v.operations.some((op) => !OPERATIONS.includes(op as Operation)) ||
      typeof v.publicKey !== "string" ||
      Buffer.from(v.publicKey, "base64").length !== 1952 ||
      Buffer.from(v.publicKey, "base64").toString("base64") !== v.publicKey ||
      hash(Buffer.from(v.publicKey, "base64")).toString("hex") !==
        v.publisher ||
      typeof v.label !== "string" ||
      !v.label ||
      Buffer.byteLength(v.label) > 64 ||
      /[\p{Cc}\p{Cf}]/u.test(v.label) ||
      integer(v.expiresAt) <= now ||
      integer(v.expiresAt) > now + 900
    )
      throw new StoreError({
        code: "publishing_grant_invalid",
        statusCode: 403,
      });
    return {
      schema: "ogen.store.publisher-grant.v1",
      grantId: hex(v.grantId),
      epoch: integer(v.epoch),
      account: hex(v.account),
      device: hex(v.device),
      publisher: hex(v.publisher),
      publicKey: v.publicKey,
      label: v.label,
      keyId: hex(v.keyId),
      keyVersion: integer(v.keyVersion),
      audience: this.audience,
      operations: v.operations as Operation[],
      expiresAt: integer(v.expiresAt),
    };
  }
  resolve = async (token: string): Promise<PublisherGrant> => {
    hex(token);
    const grant = this.grant(
      await this.call("/publishing/introspect", {
        token,
        audience: this.audience,
      }),
    );
    if (hash(Buffer.from(token, "hex")).toString("hex") !== grant.grantId)
      throw new StoreError({
        code: "publishing_grant_invalid",
        statusCode: 403,
      });
    return grant;
  };
  admit = async (
    token: string,
    grant: PublisherGrant,
    operation: Operation,
    operationId: string,
    requestDigest: string,
  ): Promise<Admission> => {
    hex(token);
    hex(operationId);
    hex(requestDigest);
    const value = await this.call("/publishing/admit", {
      token,
      audience: this.audience,
      operationId,
      operation,
      digest: requestDigest,
    });
    if (!value || typeof value !== "object")
      throw new StoreError({
        code: "publishing_reply_invalid",
        statusCode: 503,
      });
    const v = value as Record<string, unknown>,
      current = this.grant(v.grant),
      now = this.clock();
    if (
      v.schema !== "ogen.store.publisher-admission.v1" ||
      digest(current) !== digest(grant) ||
      v.epoch !== grant.epoch ||
      v.operation !== operation ||
      v.operationId !== operationId ||
      v.digest !== requestDigest ||
      integer(v.admittedAt) > now + 2 ||
      integer(v.expiresAt) <= now ||
      integer(v.expiresAt) > integer(v.admittedAt) + 15 ||
      integer(v.expiresAt) > grant.expiresAt
    )
      throw new StoreError({
        code: "publishing_admission_invalid",
        statusCode: 403,
      });
    return {
      schema: "ogen.store.publisher-admission.v1",
      permitId: hex(v.permitId),
      epoch: grant.epoch,
      operation,
      operationId,
      digest: requestDigest,
      admittedAt: integer(v.admittedAt),
      expiresAt: integer(v.expiresAt),
      grant: current,
    };
  };
}
/** Only an admitted registry link can carry these calls. No raw fetch, unsigned
 * fallback, host chosen by a publisher, or forwarded Cloud session exists. */
export function cloudPublishingClient(gen: GenRuntime): CloudPublishingClient {
  const audience = process.env.STORE_PUBLIC_URL ?? "",
    target = process.env.STORE_CLOUD_SERVICE_KEY ?? "ogen-cloud";
  let origin: URL;
  try {
    origin = new URL(audience);
  } catch {
    throw new StoreError({
      code: "publishing_origin_required",
      statusCode: 503,
    });
  }
  if (
    origin.protocol !== "https:" ||
    origin.origin !== audience ||
    origin.username ||
    origin.password
  )
    throw new StoreError({
      code: "publishing_origin_required",
      statusCode: 503,
    });
  return new CloudPublishingClient(async (path, body) => {
    const remote = gen.microservices?.[target];
    const keys = Object.entries(remote?.endpoints ?? {})
      .filter(
        ([, ep]) => ep.path === path && ep.method?.toUpperCase() === "POST",
      )
      .map(([key]) => key);
    if (keys.length !== 1)
      throw new StoreError({
        code: "publishing_cloud_link_required",
        statusCode: 503,
      });
    return callMicroserviceEndpoint(
      gen,
      keys[0]!,
      { method: "POST", body, timeoutMs: 5000, resilience: false },
      target,
    );
  }, audience);
}
