import { createHash, randomBytes } from "node:crypto";
import { CloudError } from "./errors";
export const id = () => randomBytes(32).toString("hex");
export const digest = (bytes: Uint8Array | string) =>
  createHash("sha3-256").update(bytes).digest("hex");
export function hex(value: unknown): string {
  if (typeof value !== "string" || !/^[a-f0-9]{64}$/.test(value))
    throw new CloudError("cloud_identifier_invalid");
  return value;
}
export function integer(
  value: unknown,
  min = 0,
  max = Number.MAX_SAFE_INTEGER,
): number {
  if (
    typeof value !== "number" ||
    !Number.isSafeInteger(value) ||
    value < min ||
    value > max
  )
    throw new CloudError("cloud_integer_invalid");
  return value;
}
export function label(value: unknown, max = 64): string {
  if (
    typeof value !== "string" ||
    value.length < 1 ||
    Buffer.byteLength(value) > max ||
    /[\p{Cc}\p{Cf}]/u.test(value)
  )
    throw new CloudError("cloud_label_invalid");
  return value;
}
export function address(value: unknown): string {
  if (
    typeof value !== "string" ||
    value.length > 86 ||
    !/^[a-zA-Z0-9_-][a-zA-Z0-9._-]{0,63}@ogen-technologies\.com$/i.test(value)
  )
    throw new CloudError("cloud_address_invalid");
  const result = value.toLowerCase();
  if (
    [
      "admin",
      "administrator",
      "root",
      "security",
      "support",
      "abuse",
      "postmaster",
      "noreply",
    ].includes(result.split("@")[0]!)
  )
    throw new CloudError("cloud_address_reserved");
  if (result.includes("..") || result.split("@")[0]!.endsWith("."))
    throw new CloudError("cloud_address_invalid");
  return result;
}
export function base64(value: unknown, min: number, max: number): Buffer {
  if (
    typeof value !== "string" ||
    value.length > Math.ceil(max / 3) * 4 ||
    !/^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(
      value,
    )
  )
    throw new CloudError("cloud_base64_invalid");
  const bytes = Buffer.from(value, "base64");
  if (
    bytes.length < min ||
    bytes.length > max ||
    bytes.toString("base64") !== value
  )
    throw new CloudError("cloud_base64_invalid");
  return bytes;
}
export function origin(value: string): string {
  const url = new URL(value);
  if (
    url.protocol !== "https:" ||
    url.username ||
    url.password ||
    url.pathname !== "/" ||
    url.search ||
    url.hash
  )
    throw new CloudError("cloud_https_origin_required", 503);
  return url.origin;
}
export function object(
  value: unknown,
  keys: string[],
): asserts value is Record<string, unknown> {
  if (
    !value ||
    typeof value !== "object" ||
    Array.isArray(value) ||
    Object.keys(value).some((key) => !keys.includes(key))
  )
    throw new CloudError("cloud_object_invalid");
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
  const encoded = JSON.stringify(value);
  if (encoded === undefined) throw new CloudError("cloud_value_invalid");
  return encoded;
}
