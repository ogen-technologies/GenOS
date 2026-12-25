import { EntityCore } from "@ogen-technologies/gen-node/entity";
import { StoreError } from "../../services/errors";
export function canonical(value: unknown): string {
  if (typeof value === "number" && !Number.isSafeInteger(value))
    throw new Error("system_number_invalid");
  if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`;
  if (value && typeof value === "object")
    return `{${Object.entries(value)
      .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
      .map(([key, v]) => `${JSON.stringify(key)}:${canonical(v)}`)
      .join(",")}}`;
  return JSON.stringify(value);
}
export const CHUNK_BYTES = 1024 * 1024;
export const IMAGE_BYTES = 128 * CHUNK_BYTES;
export const EMPTY_CHECKPOINT = {
  root: 0,
  timestamp: 0,
  snapshot: 0,
  targets: 0,
  observed_time: 0,
  timestamp_hash: "",
  snapshot_hash: "",
  targets_hash: "",
};
export type Checkpoint = typeof EMPTY_CHECKPOINT;
export type Bundle = {
  target: string;
  timestamp: object;
  snapshot: object;
  targets: object;
};
export type Verified = {
  schema: number;
  release: Record<string, unknown>;
  sha256: string;
  bytes: number;
  target: string;
  checkpoint: Checkpoint;
};
export type Head = {
  revision: number;
  payload: {
    bundle: Bundle;
    verified: Verified;
    chunks: string[];
    withdrawn: boolean;
  };
};
export class SystemReleaseEntity extends EntityCore {
  static target(value: string): string {
    if (
      !/^(experimental|candidate|stable)\/[a-z0-9][a-z0-9_-]{0,63}\/[a-z0-9][a-z0-9._-]{0,95}$/.test(
        value,
      )
    )
      throw new StoreError({ code: "system_target_invalid", statusCode: 400 });
    return value;
  }
  static digest(value: string): string {
    if (!/^[a-f0-9]{64}$/.test(value))
      throw new StoreError({ code: "system_digest_invalid", statusCode: 400 });
    return value;
  }
  static chunks(chunks: string[]) {
    if (!Array.isArray(chunks) || !chunks.length || chunks.length > 128)
      throw new StoreError({ code: "system_chunk_budget", statusCode: 400 });
    chunks.forEach(SystemReleaseEntity.digest);
    return chunks;
  }
  static bundle(value: Bundle) {
    this.target(value.target);
    if (Buffer.byteLength(JSON.stringify(value)) > 512 * 1024)
      throw new StoreError({ code: "system_metadata_budget", statusCode: 400 });
    // Each repository has one target. Publishing its head cannot expose missing
    // artifacts belonging to other devices or channels in the same snapshot.
    const targets = (value.targets as { signed?: { targets?: object } })?.signed
      ?.targets;
    if (
      !targets ||
      Object.keys(targets).length !== 1 ||
      !Object.hasOwn(targets, value.target)
    )
      throw new StoreError({ code: "system_target_scope", statusCode: 400 });
    return value;
  }
}
