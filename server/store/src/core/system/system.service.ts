import Gen from "@ogen-technologies/gen-node";
import {
  ServiceCore,
  ServiceCoreWithoutEntity,
} from "@ogen-technologies/gen-node/service";
import path from "node:path";
import { Readable } from "node:stream";
import model from "./system.model";
import { SystemRepository } from "./system.repository";
import {
  SystemReleaseEntity,
  EMPTY_CHECKPOINT,
  CHUNK_BYTES,
  canonical,
  type Bundle,
  type Head,
} from "./system.entity";
import { requireAuthority, type Authority } from "../../services/authority";
import { StoreError } from "../../services/errors";
import { SystemObjects } from "../../services/system/objects";
import { SystemValidator } from "../../services/system/validator";
export class SystemService extends ServiceCoreWithoutEntity {
  private readonly records: SystemRepository;
  private readonly objects: SystemObjects;
  private readonly validator: SystemValidator;
  private mutations = 0;
  constructor(
    core: ServiceCore,
    objects?: SystemObjects,
    validator?: SystemValidator,
  ) {
    super();
    this.records = new SystemRepository(core.repository);
    this.objects =
      objects ??
      new SystemObjects(
        path.resolve(
          process.env.STORE_SYSTEM_OBJECTS_DIR ?? ".private/system-objects/v1",
        ),
      );
    this.validator = validator ?? new SystemValidator();
    Gen.registerShutdownHook(async () => this.validator.close());
  }
  upload = async (encoded: string, authority: Authority) => {
    requireAuthority(authority, "system-publish");
    if (
      encoded.length > Math.ceil(CHUNK_BYTES / 3) * 4 ||
      !/^[A-Za-z0-9+/]*={0,2}$/.test(encoded)
    )
      throw new StoreError({ code: "system_chunk_invalid", statusCode: 400 });
    const bytes = Buffer.from(encoded, "base64");
    if (bytes.toString("base64") !== encoded)
      throw new StoreError({ code: "system_chunk_invalid", statusCode: 400 });
    if (this.mutations)
      throw new StoreError({
        code: "system_publication_busy",
        statusCode: 409,
      });
    this.mutations++;
    try {
      return { sha256: await this.objects.put(bytes), bytes: bytes.length };
    } finally {
      this.mutations--;
    }
  };
  publish = async (
    bundle: Bundle,
    chunks: string[],
    authority: Authority,
    promotion = false,
  ) => {
    const actor = requireAuthority(
      authority,
      promotion ? "system-promote" : "system-publish",
    );
    SystemReleaseEntity.bundle(bundle);
    SystemReleaseEntity.chunks(chunks);
    canonical(bundle); // Reject lossy numeric normalization before native verification.
    if (!promotion && !bundle.target.startsWith("experimental/"))
      throw new StoreError({
        code: "system_promotion_required",
        statusCode: 403,
      });
    if (this.mutations)
      throw new StoreError({
        code: "system_publication_busy",
        statusCode: 409,
      });
    this.mutations++;
    try {
      const previous = await this.records.head(bundle.target);
      const verified = await this.validator.verify(
        bundle,
        previous?.payload.verified.checkpoint ?? EMPTY_CHECKPOINT,
      );
      const [, device, variant] = bundle.target.split("/");
      if (
        verified.release.device !== device ||
        verified.release.variant !== variant
      )
        throw new StoreError({
          code: "system_target_mismatch",
          statusCode: 400,
        });
      if (
        previous &&
        (Number(verified.release.sequence) <
          Number(previous.payload.verified.release.sequence) ||
          (verified.release.sequence ===
            previous.payload.verified.release.sequence &&
            canonical(verified.release) !==
              canonical(previous.payload.verified.release)))
      )
        throw new StoreError({
          code: "system_release_rollback",
          statusCode: 409,
        });
      if (
        previous?.payload.withdrawn &&
        verified.checkpoint.timestamp <=
          previous.payload.verified.checkpoint.timestamp
      )
        throw new StoreError({
          code: "system_withdrawal_requires_new_metadata",
          statusCode: 409,
        });
      if (promotion) {
        const parts = bundle.target.split("/");
        const channel =
          parts[0] === "stable"
            ? "candidate"
            : parts[0] === "candidate"
              ? "experimental"
              : null;
        const source = channel
          ? await this.records.head(`${channel}/${parts[1]}/${parts[2]}`)
          : null;
        if (
          !source ||
          source.payload.withdrawn ||
          source.payload.verified.sha256 !== verified.sha256 ||
          canonical(source.payload.verified.release) !==
            canonical(verified.release)
        )
          throw new StoreError({
            code: "system_previous_channel_required",
            statusCode: 409,
          });
      }
      await this.objects.verify(chunks, verified.sha256, verified.bytes);
      const release = verified.release;
      const id = `release:${String(release.device)}:${String(release.variant)}:${String(release.os_version)}`;
      await this.records.immutable(
        id,
        `${String(release.device)}/${String(release.variant)}`,
        { release, sha256: verified.sha256, bytes: verified.bytes, chunks },
        actor,
      );
      await this.records.immutable(
        `receipt:${bundle.target}:${verified.checkpoint.timestamp_hash}`,
        bundle.target,
        // The immutable signed publication excludes its changing verification
        // clock. The CAS head retains the complete latest trusted checkpoint.
        {
          bundle,
          release,
          sha256: verified.sha256,
          bytes: verified.bytes,
          chunks,
        },
        actor,
      );
      await this.records.advance(
        bundle.target,
        previous,
        { bundle, verified, chunks, withdrawn: false },
        actor,
      );
      return {
        target: bundle.target,
        artifact: verified.sha256,
        version: String(release.os_version),
      };
    } finally {
      this.mutations--;
    }
  };
  withdraw = async (target: string, authority: Authority) => {
    const actor = requireAuthority(authority, "system-withdraw");
    SystemReleaseEntity.target(target);
    const head = await this.available(target);
    await this.records.advance(
      target,
      head,
      { ...head.payload, withdrawn: true },
      actor,
    );
    return { withdrawn: true };
  };
  private async available(target: string): Promise<Head> {
    SystemReleaseEntity.target(target);
    const head = await this.records.head(target);
    if (!head || head.payload.withdrawn)
      throw new StoreError({
        code: "system_release_unavailable",
        statusCode: 404,
      });
    return head;
  }
  metadata = async (target: string, role: string, version?: string) => {
    const head = await this.available(target);
    if (role === "root") return this.validator.rootBytes();
    if (role !== "timestamp" && role !== "snapshot" && role !== "targets")
      throw new StoreError({ code: "system_role_invalid", statusCode: 400 });
    if (
      role !== "timestamp" &&
      version !== String(head.payload.verified.checkpoint[role])
    )
      throw new StoreError({
        code: "system_metadata_version",
        statusCode: 404,
      });
    return Buffer.from(canonical(head.payload.bundle[role]));
  };
  download = async (target: string, artifact: string, range: string) => {
    const head = await this.available(target);
    SystemReleaseEntity.digest(artifact);
    if (artifact !== head.payload.verified.sha256)
      throw new StoreError({
        code: "system_artifact_unavailable",
        statusCode: 404,
      });
    const match = /^bytes=(0|[1-9][0-9]*)-(0|[1-9][0-9]*)$/.exec(range);
    const start = Number(match?.[1]),
      end = Number(match?.[2]);
    const total = head.payload.verified.bytes;
    if (
      !match ||
      !Number.isSafeInteger(start) ||
      !Number.isSafeInteger(end) ||
      end >= total ||
      end - start + 1 > 4 * 1024 * 1024 ||
      start > end
    )
      throw new StoreError({ code: "system_range_invalid", statusCode: 416 });
    const source = this;
    async function* blocks() {
      let offset = start;
      for (
        let index = Math.floor(start / CHUNK_BYTES);
        index < head.payload.chunks.length && offset <= end;
        index++
      ) {
        const active = await source.available(target);
        if (active.payload.verified.sha256 !== artifact)
          throw new Error("system_artifact_withdrawn");
        const bytes = await source.objects.get(head.payload.chunks[index]!);
        for (
          let local = offset % CHUNK_BYTES;
          local < bytes.length && offset <= end;
          local += 65536
        ) {
          const block = bytes.subarray(
            local,
            Math.min(bytes.length, local + 65536, local + end - offset + 1),
          );
          offset += block.length;
          yield block;
        }
      }
      if (offset !== end + 1) throw new Error("system_image_incomplete");
    }
    return {
      stream: Readable.from(blocks(), { highWaterMark: 65536 }),
      start,
      end,
      total,
    };
  };
}
export default Gen.createModuleService(
  "store",
  SystemReleaseEntity,
  model,
  ({ service }) => new SystemService(service),
);
