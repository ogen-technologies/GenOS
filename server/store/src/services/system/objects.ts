import { constants } from "node:fs";
import { mkdir, open, link, unlink, opendir } from "node:fs/promises";
import path from "node:path";
import { createHash, randomUUID } from "node:crypto";
import {
  CHUNK_BYTES,
  IMAGE_BYTES,
  SystemReleaseEntity,
} from "../../core/system/system.entity";
/** Only public, signed OS payloads. No unit provisioning, calibration, keys or
 * hardware evidence is accepted here. Bounded content-addressed chunks. */
export class SystemObjects {
  constructor(private readonly directory: string) {}
  async put(bytes: Buffer) {
    if (!bytes.length || bytes.length > CHUNK_BYTES)
      throw new Error("system_chunk_budget");
    const digest = createHash("sha256").update(bytes).digest("hex");
    await mkdir(this.directory, { recursive: true, mode: 0o700 });
    let count = 0;
    const directory = await opendir(this.directory);
    for await (const _entry of directory) {
      if (++count > 4096) throw new Error("system_object_budget");
    }
    const temporary = path.join(this.directory, `.${randomUUID()}.pending`);
    const file = await open(temporary, "wx", 0o600);
    try {
      try {
        await file.writeFile(bytes);
        await file.sync();
      } finally {
        await file.close();
      }
      try {
        await link(temporary, path.join(this.directory, digest));
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error;
        await this.get(digest);
      }
      const parent = await open(this.directory, "r");
      try {
        await parent.sync();
      } finally {
        await parent.close();
      }
    } finally {
      await unlink(temporary);
    }
    return digest;
  }
  async get(digest: string) {
    SystemReleaseEntity.digest(digest);
    const file = await open(
      path.join(this.directory, digest),
      constants.O_RDONLY | constants.O_NOFOLLOW,
    );
    try {
      const info = await file.stat();
      if (!info.isFile() || info.size > CHUNK_BYTES || info.size === 0)
        throw new Error("system_chunk_invalid");
      const bytes = Buffer.alloc(info.size);
      let offset = 0;
      while (offset < bytes.length) {
        const result = await file.read(
          bytes,
          offset,
          bytes.length - offset,
          offset,
        );
        if (!result.bytesRead) throw new Error("system_chunk_truncated");
        offset += result.bytesRead;
      }
      if (createHash("sha256").update(bytes).digest("hex") !== digest)
        throw new Error("system_chunk_corrupt");
      return bytes;
    } finally {
      await file.close();
    }
  }
  async verify(chunks: string[], digest: string, length: number) {
    SystemReleaseEntity.chunks(chunks);
    SystemReleaseEntity.digest(digest);
    if (!Number.isSafeInteger(length) || length <= 0 || length > IMAGE_BYTES)
      throw new Error("system_image_budget");
    const hash = createHash("sha256");
    let bytes = 0;
    for (const [i, chunk] of chunks.entries()) {
      const input = await this.get(chunk);
      if (i < chunks.length - 1 && input.length !== CHUNK_BYTES)
        throw new Error("system_chunk_layout");
      bytes += input.length;
      if (bytes > length) throw new Error("system_image_length");
      hash.update(input);
    }
    if (bytes !== length || hash.digest("hex") !== digest)
      throw new Error("system_image_hash");
  }
}
