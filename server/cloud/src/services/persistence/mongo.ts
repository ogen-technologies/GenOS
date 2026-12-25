import type { IDataRepository } from "@ogen-technologies/gen-node/data";
import { CloudError } from "../errors";
import type { Kind, RecordRow, Repository, Transaction } from "./records";
type Session = {
  withTransaction<T>(work: () => Promise<T>, options?: object): Promise<T>;
  endSession(): Promise<void>;
};
type Query<T> = {
  session(session: Session): Query<T>;
  lean(): Query<T>;
  exec(): Promise<T>;
  maxTimeMS(milliseconds: number): Query<T>;
  sort(value: object): Query<T>;
  limit(value: number): Query<T>;
};
type Native = {
  db: { startSession(): Promise<Session> };
  createIndexes(): Promise<unknown>;
  findOne(filter: object): Query<RecordRow | null>;
  find(filter: object): Query<RecordRow[]>;
  create(rows: RecordRow[], options: { session: Session }): Promise<unknown>;
  updateOne(
    filter: object,
    update: object,
    options: { session: Session },
  ): Promise<{ matchedCount: number }>;
};
/** Real Mongo replica-set transactions. No standalone/in-memory fallback. */
export class MongoRepository implements Repository {
  private readonly native: Native;
  private initialized: Promise<void> | undefined;
  constructor(repository: IDataRepository) {
    this.native = repository.native as Native;
  }
  private ensure(): Promise<void> {
    if (!this.native?.createIndexes)
      throw new CloudError("cloud_indexes_required", 503);
    return (this.initialized ??= this.native
      .createIndexes()
      .then(() => undefined)
      .catch((error) => {
        this.initialized = undefined;
        throw error;
      }));
  }
  async readiness(): Promise<boolean> {
    await this.run((tx) => tx.read("health:transaction-read-probe"));
    return true;
  }
  private record(row: RecordRow) {
    const expiry = [
      "challenge",
      "session",
      "rate",
      "enrollment",
      "recovery-challenge",
      "receive-capability",
      "push-event",
    ].includes(row.kind)
      ? Number(row.payload.expiresAt)
      : 0;
    return {
      ...row,
      ...(expiry ? { expiresAt: new Date(expiry * 1000) } : {}),
    };
  }
  async run<T>(work: (tx: Transaction) => Promise<T>): Promise<T> {
    if (!this.native?.db?.startSession)
      throw new CloudError("cloud_transaction_driver_required", 503);
    await this.ensure();
    const session = await this.native.db.startSession();
    const tx: Transaction = {
      read: (key) =>
        this.native
          .findOne({ key })
          .session(session)
          .lean()
          .maxTimeMS(5000)
          .exec(),
      insert: async (row) => {
        await this.native.create([this.record(row)], { session });
      },
      replace: async (row, expected) => {
        const expiresAt = (this.record(row) as RecordRow & { expiresAt?: Date })
          .expiresAt;
        const result = await this.native.updateOne(
          { key: row.key, revision: expected },
          {
            $set: {
              payload: row.payload,
              revision: row.revision,
              ...(expiresAt ? { expiresAt } : {}),
            },
          },
          { session },
        );
        if (result.matchedCount !== 1)
          throw new CloudError("cloud_revision_changed", 409);
      },
      fence: async (key, expected) => {
        const result = await this.native.updateOne(
          { key, revision: expected },
          { $inc: { revision: 1 } },
          { session },
        );
        if (result.matchedCount !== 1)
          throw new CloudError("cloud_revision_changed", 409);
      },
      page: (kind: Kind, account, after, limit) =>
        this.native
          .find({ kind, account, key: { $gt: after } })
          .session(session)
          .lean()
          .sort({ key: 1 })
          .limit(limit)
          .maxTimeMS(5000)
          .exec(),
    };
    try {
      return await session.withTransaction(() => work(tx), {
        readConcern: { level: "snapshot" },
        writeConcern: { w: "majority", j: true },
        maxCommitTimeMS: 5000,
        timeoutMS: 10000,
      });
    } catch (error) {
      if ((error as { code?: number })?.code === 11000)
        throw new CloudError("cloud_identity_or_revision_conflict", 409);
      throw error;
    } finally {
      await session.endSession();
    }
  }
}
