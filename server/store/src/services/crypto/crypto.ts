import { ManifestValidator } from "./manifest-validator";
import { Worker } from "node:worker_threads";
import path from "node:path";
import {
  PACKAGE_LIMIT,
  ENVELOPE_LIMIT,
  type VerifiedRelease,
} from "../../core/catalog/package";
/** Bounded worker isolation: cryptography never runs in the HTTP event loop. */
export class StoreCrypto {
  private readonly worker: Worker;
  private readonly manifests = new ManifestValidator();
  private readonly pending = new Map<
    number,
    {
      resolve: (value: unknown) => void;
      reject: (error: Error) => void;
      timer: NodeJS.Timeout;
    }
  >();
  private sequence = 0;
  private closed = false;
  readonly ready: Promise<void>;
  constructor(keyPath: string) {
    this.worker = new Worker(path.join(__dirname, "worker.mjs"), {
      workerData: { keyPath },
      resourceLimits: {
        maxOldGenerationSizeMb: 96,
        maxYoungGenerationSizeMb: 16,
      },
    });
    const workerReady = new Promise<void>((resolve, reject) => {
      const timeout = setTimeout(() => {
        reject(new Error("crypto_start_timeout"));
        void this.close();
      }, 10000);
      this.worker.on("message", (message) => {
        if (message.ready) {
          clearTimeout(timeout);
          resolve();
          return;
        }
        const job = this.pending.get(message.id);
        if (!job) return;
        clearTimeout(job.timer);
        this.pending.delete(message.id);
        if (message.error) job.reject(new Error(String(message.error)));
        else job.resolve(message.result);
      });
      this.worker.once("error", () => {
        clearTimeout(timeout);
        reject(new Error("crypto_unavailable"));
        void this.close();
      });
      this.worker.once("exit", () => {
        clearTimeout(timeout);
        reject(new Error("crypto_unavailable"));
        this.rejectPending();
      });
    });
    this.ready = Promise.all([workerReady, this.manifests.health()])
      .then(() => undefined)
      .catch(async (error) => {
        await this.close();
        throw error;
      });
  }
  private rejectPending() {
    this.closed = true;
    for (const job of this.pending.values()) {
      clearTimeout(job.timer);
      job.reject(new Error("crypto_unavailable"));
    }
    this.pending.clear();
  }
  private async execute(
    operation: string,
    bytes: Uint8Array,
    context = "",
  ): Promise<unknown> {
    if (
      this.closed ||
      bytes.byteLength >
        (operation === "open" ? ENVELOPE_LIMIT : PACKAGE_LIMIT) ||
      this.pending.size >= 2
    )
      throw new Error("crypto_busy");
    await this.ready;
    if (this.closed || this.pending.size >= 2) throw new Error("crypto_busy");
    const id = ++this.sequence;
    if (!Number.isSafeInteger(id)) {
      await this.close();
      throw new Error("crypto_exhausted");
    }
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        void this.close();
      }, 120000);
      this.pending.set(id, { resolve, reject, timer });
      this.worker.postMessage({ id, operation, bytes, context });
    });
  }
  async verify(bytes: Uint8Array): Promise<VerifiedRelease> {
    if (bytes.byteLength < 16 || bytes.byteLength > PACKAGE_LIMIT)
      throw new Error("package_invalid");
    const owned = Buffer.from(bytes);
    const result = (await this.execute("verify", owned)) as VerifiedRelease;
    const project = await this.manifests.validatePackage(owned);
    if (
      (result.manifest.abi === 6) !== Boolean(project) ||
      (project && project.programDigest !== result.programDigest)
    )
      throw new Error("package_invalid");
    return { ...result, ...(project ? { project } : {}) };
  }
  async health(): Promise<void> {
    await this.ready;
    if (this.closed) throw new Error("crypto_unavailable");
    await this.manifests.health();
  }
  async seal(bytes: Uint8Array, artifact: string): Promise<Buffer> {
    return Buffer.from(
      (await this.execute("seal", bytes, artifact)) as Uint8Array,
    );
  }
  async open(bytes: Uint8Array, artifact: string): Promise<Buffer> {
    return Buffer.from(
      (await this.execute("open", bytes, artifact)) as Uint8Array,
    );
  }
  async close(): Promise<void> {
    this.rejectPending();
    this.manifests.close();
    await this.worker.terminate();
  }
}
