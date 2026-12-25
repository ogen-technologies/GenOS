import { spawn, type ChildProcess } from "node:child_process";
import path from "node:path";
import { open } from "node:fs/promises";
import { constants } from "node:fs";
import { createHash } from "node:crypto";
import type {
  Bundle,
  Checkpoint,
  Verified,
} from "../../core/system/system.entity";
/** The same no_std verifier as the client. Production paths and trust pins are
 * configured by the operator; none come from an HTTP request. */
export class SystemValidator {
  private readonly children = new Set<ChildProcess>();
  constructor(
    private readonly executable = process.env.OGEN_UPDATE_VALIDATOR ?? "",
    private readonly root = process.env.OGEN_UPDATE_ROOT ?? "",
    private readonly pin = process.env.OGEN_UPDATE_ROOT_SHA256 ?? "",
  ) {}
  async rootBytes() {
    if (!path.isAbsolute(this.root) || !/^[a-f0-9]{64}$/.test(this.pin))
      throw new Error("system_trust_unconfigured");
    const file = await open(
      this.root,
      constants.O_RDONLY | constants.O_NOFOLLOW,
    );
    try {
      const info = await file.stat();
      if (!info.isFile() || !info.size || info.size > 128 * 1024)
        throw new Error("system_root_invalid");
      const bytes = Buffer.alloc(info.size);
      let offset = 0;
      while (offset < bytes.length) {
        const result = await file.read(
          bytes,
          offset,
          bytes.length - offset,
          offset,
        );
        if (!result.bytesRead) throw new Error("system_root_truncated");
        offset += result.bytesRead;
      }
      if (createHash("sha256").update(bytes).digest("hex") !== this.pin)
        throw new Error("system_root_changed");
      return bytes;
    } finally {
      await file.close();
    }
  }
  async verify(bundle: Bundle, checkpoint: Checkpoint): Promise<Verified> {
    await this.rootBytes();
    if (!path.isAbsolute(this.executable) || this.children.size >= 2)
      throw new Error("system_validator_unavailable");
    const input = Buffer.from(JSON.stringify({ ...bundle, checkpoint }));
    if (input.length > 512 * 1024) throw new Error("system_metadata_budget");
    return new Promise((resolve, reject) => {
      const child = spawn(
        this.executable,
        ["verify-bundle", this.root, this.pin],
        { shell: false, stdio: ["pipe", "pipe", "pipe"] },
      );
      this.children.add(child);
      const chunks: Buffer[] = [];
      let total = 0;
      let finished = false;
      const finish = (error?: Error, value?: Verified) => {
        if (finished) return;
        finished = true;
        clearTimeout(timer);
        if (error) reject(error);
        else resolve(value!);
      };
      const timer = setTimeout(() => {
        child.kill("SIGKILL");
        finish(new Error("system_validator_timeout"));
      }, 10000);
      child.stdout!.on("data", (bytes: Buffer) => {
        total += bytes.length;
        if (total > 16384) {
          child.kill("SIGKILL");
          finish(new Error("system_validator_output"));
        } else chunks.push(bytes);
      });
      child.stderr!.on("data", (bytes: Buffer) => {
        total += bytes.length;
        if (total > 16384) {
          child.kill("SIGKILL");
          finish(new Error("system_validator_output"));
        }
      });
      child.once("error", () => {
        this.children.delete(child);
        finish(new Error("system_validator_unavailable"));
      });
      child.once("close", (code, signal) => {
        this.children.delete(child);
        if (code || signal) {
          finish(new Error("system_metadata_invalid"));
          return;
        }
        try {
          const result = JSON.parse(
            Buffer.concat(chunks).toString(),
          ) as Verified;
          if (result.schema !== 1 || result.target !== bundle.target)
            throw new Error("system_contract_mismatch");
          finish(undefined, result);
        } catch {
          finish(new Error("system_metadata_invalid"));
        }
      });
      child.stdin!.on("error", () => {
        child.kill("SIGKILL");
        finish(new Error("system_validator_unavailable"));
      });
      child.stdin!.end(input);
    });
  }
  close() {
    for (const child of this.children) child.kill("SIGKILL");
  }
}
