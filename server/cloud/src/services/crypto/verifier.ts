import { Worker } from "node:worker_threads";
import path from "node:path";
import { CloudError } from "../errors";
export type SignatureContext =
  | "ogen.cloud.authentication.v1"
  | "ogen.cloud.portfolio.manifest.v2"
  | "ogen.cloud.recovery.kit.v2"
  | "ogen.cloud.recovery.proof.v2"
  | "ogen.cloud.device.approval.v2"
  | "ogen.push.publish.v1"
  | "ogen.store.publisher.proof.v1";
export interface SignatureVerifier {
  close?(): Promise<void>;
  verify(
    publicKey: Uint8Array,
    message: Uint8Array,
    signature: Uint8Array,
    context?: SignatureContext,
  ): Promise<boolean>;
}
/** One bounded worker; no PQ cryptography runs in the HTTP event loop. */
export class WasmVerifier implements SignatureVerifier {
  private readonly worker: Worker;
  private readonly pending = new Map<
    number,
    {
      resolve: (valid: boolean) => void;
      reject: (error: Error) => void;
      timer: NodeJS.Timeout;
    }
  >();
  private sequence = 0;
  private closed = false;
  readonly ready: Promise<void>;
  constructor() {
    this.worker = new Worker(path.join(__dirname, "verify.mjs"), {
      resourceLimits: {
        maxOldGenerationSizeMb: 64,
        maxYoungGenerationSizeMb: 8,
      },
    });
    this.ready = new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        reject(new CloudError("cloud_crypto_unavailable", 503));
        void this.close();
      }, 10000);
      this.worker.on("message", (msg) => {
        if (msg.ready) {
          clearTimeout(timer);
          resolve();
          return;
        }
        const pending = this.pending.get(msg.id);
        if (pending) {
          this.pending.delete(msg.id);
          clearTimeout(pending.timer);
          pending.resolve(msg.valid === true);
        }
      });
      this.worker.on("error", () => {
        clearTimeout(timer);
        reject(new CloudError("cloud_crypto_unavailable", 503));
        void this.close();
      });
      this.worker.on("exit", () => {
        clearTimeout(timer);
        reject(new CloudError("cloud_crypto_unavailable", 503));
        this.rejectAll();
      });
    });
  }
  private rejectAll() {
    this.closed = true;
    for (const pending of this.pending.values()) {
      clearTimeout(pending.timer);
      pending.reject(new CloudError("cloud_crypto_unavailable", 503));
    }
    this.pending.clear();
  }
  async verify(
    publicKey: Uint8Array,
    message: Uint8Array,
    signature: Uint8Array,
    context: SignatureContext = "ogen.cloud.authentication.v1",
  ): Promise<boolean> {
    await this.ready;
    if (
      this.closed ||
      this.pending.size >= 2 ||
      publicKey.length !== 1952 ||
      message.length > 32768 ||
      signature.length !== 3309
    )
      throw new CloudError("cloud_crypto_busy", 503);
    const id = ++this.sequence;
    if (!Number.isSafeInteger(id)) {
      await this.close();
      throw new CloudError("cloud_crypto_unavailable", 503);
    }
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        void this.close();
      }, 5000);
      this.pending.set(id, { resolve, reject, timer });
      this.worker.postMessage({ id, publicKey, message, signature, context });
    });
  }
  async close() {
    this.rejectAll();
    await this.worker.terminate();
  }
}
