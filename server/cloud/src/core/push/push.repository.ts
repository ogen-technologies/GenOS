import type { IDataRepository } from "@ogen-technologies/gen-node/data";
import { MongoRepository } from "../../services/persistence/mongo";
import { CloudError } from "../../services/errors";
import { id } from "../../services/validation";
type Change = {
  _id: unknown;
  operationType?: string;
  updateDescription?: { updatedFields: Record<string, unknown> };
  fullDocument?: { kind: string; account: string; key: string };
};
type Stream = {
  on(event: "change", handler: (change: Change) => void): Stream;
  on(event: "error", handler: (error: unknown) => void): Stream;
  close(): Promise<void>;
};
type Watched = { watch(pipeline: object[], options: object): Stream };
/** The owning repository guards the public native model contract. It never
 * opens another Mongo client or treats change events as delivery authority. */
export class PushRepository extends MongoRepository {
  private readonly watched: Watched;
  private resume: unknown;
  constructor(repository: IDataRepository) {
    super(repository);
    this.watched = repository.native as Watched;
  }
  async observe(
    signal: AbortSignal,
    changed: (account: string, kind: string, key: string) => void,
    gap: () => void,
  ): Promise<() => Promise<void>> {
    if (typeof this.watched?.watch !== "function")
      throw new CloudError("push_change_stream_required", 503);
    const probe = `push-watch:${id()}`;
    let finish!: () => void,
      fail!: (error: unknown) => void,
      stopped = false;
    const ready = new Promise<void>((resolve, reject) => {
      finish = resolve;
      fail = reject;
    });
    const stream = this.watched.watch(
      [
        {
          $match: {
            "fullDocument.kind": {
              $in: [
                "push-event",
                "receive-capability",
                "push-receiver",
                "device",
                "account",
                "rate",
              ],
            },
          },
        },
      ],
      {
        fullDocument: "updateLookup",
        maxAwaitTimeMS: 60000,
        batchSize: 32,
        ...(this.resume ? { resumeAfter: this.resume } : {}),
      },
    );
    const timer = setTimeout(
      () => fail(new CloudError("push_watch_readiness_timeout", 503)),
      5000,
    );
    const close = async () => {
      if (stopped) return;
      stopped = true;
      clearTimeout(timer);
      signal.removeEventListener("abort", abort);
      await stream.close();
    };
    const abort = () => {
      fail(new CloudError("push_stopped", 503));
      void close();
    };
    stream
      .on("change", (change) => {
        if (stopped || signal.aborted) return;
        this.resume = change._id;
        if (
          change.operationType === "update" &&
          !Object.keys(change.updateDescription?.updatedFields ?? {}).some(
            (k) => k === "payload" || k.startsWith("payload."),
          )
        )
          return;
        const row = change.fullDocument;
        if (row?.key === probe) finish();
        else if (row && row.kind !== "rate")
          changed(row.account, row.kind, row.key);
      })
      .on("error", (error) => {
        if (!stopped) {
          this.resume = undefined;
          fail(error);
          gap();
          void close();
        }
      });
    signal.addEventListener("abort", abort, { once: true });
    try {
      await this.run((tx) =>
        tx.insert({
          key: probe,
          kind: "rate",
          account: "system",
          revision: 1,
          payload: { expiresAt: Math.floor(Date.now() / 1000) + 120 },
        }),
      );
      await ready;
      if (signal.aborted || stopped) throw new CloudError("push_stopped", 503);
      clearTimeout(timer);
      return close;
    } catch (error) {
      await close();
      throw error;
    }
  }
}
