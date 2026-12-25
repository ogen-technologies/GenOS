import { mkdir, open, link, unlink } from "node:fs/promises";
import { constants } from "node:fs";
import path from "node:path";
import { randomUUID } from "node:crypto";
import { StoreCrypto } from "../crypto/crypto";
import {
  hash,
  PACKAGE_LIMIT,
  ENVELOPE_LIMIT,
} from "../../core/catalog/package";
export class ArtifactStore {
  constructor(
    private readonly directory: string,
    private readonly crypto: StoreCrypto,
  ) {}
  private filename(digest: string): string {
    if (!/^[a-f0-9]{64}$/.test(digest)) throw new Error("artifact_invalid");
    return path.join(this.directory, `${digest}.xgf3`);
  }
  async put(bytes: Buffer, digest: string): Promise<void> {
    if (bytes.length > PACKAGE_LIMIT || hash(bytes).toString("hex") !== digest)
      throw new Error("artifact_invalid");
    await mkdir(this.directory, { recursive: true, mode: 0o700 });
    const target = this.filename(digest),
      temporary = path.join(this.directory, `.${randomUUID()}.pending`);
    const encrypted = await this.crypto.seal(bytes, digest);
    try {
      const file = await open(temporary, "wx", 0o600);
      try {
        await file.writeFile(encrypted);
        await file.sync();
      } finally {
        await file.close();
      }
      try {
        await link(temporary, target);
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error;
        const previous = await this.get(digest);
        previous.fill(0);
      }
    } finally {
      encrypted.fill(0);
      await unlink(temporary).catch(() => {});
    }
    const folder = await open(this.directory, "r");
    try {
      await folder.sync();
    } finally {
      await folder.close();
    }
  }
  async get(digest: string): Promise<Buffer> {
    const file = await open(
      this.filename(digest),
      constants.O_RDONLY | constants.O_NOFOLLOW,
    );
    let encrypted: Buffer;
    try {
      const metadata = await file.stat();
      if (!metadata.isFile() || metadata.size > ENVELOPE_LIMIT)
        throw new Error("artifact_invalid");
      encrypted = await file.readFile();
      if (encrypted.length > ENVELOPE_LIMIT) {
        encrypted.fill(0);
        throw new Error("artifact_invalid");
      }
    } finally {
      await file.close();
    }
    let bytes: Buffer;
    try {
      bytes = await this.crypto.open(encrypted, digest);
    } finally {
      encrypted.fill(0);
    }
    if (hash(bytes).toString("hex") !== digest) {
      bytes.fill(0);
      throw new Error("artifact_invalid");
    }
    return bytes;
  }
}
