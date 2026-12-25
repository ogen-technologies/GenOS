import type { IDataRepository } from "@ogen-technologies/gen-node/data";
import { StoreError } from "../../services/errors";
export class ReviewsRepository {
  constructor(private readonly repository: IDataRepository) {}
  get = (filter: Record<string, unknown>) => this.repository.findOne(filter);
  create = (record: object) => this.repository.create(record);
  private native() {
    const native = this.repository.native as {
      aggregate: (pipeline: object[]) => Promise<Record<string, unknown>[]>;
      updateOne: (
        filter: object,
        update: object,
      ) => Promise<{ matchedCount: number }>;
    };
    if (
      typeof native?.aggregate !== "function" ||
      typeof native?.updateOne !== "function"
    )
      throw new StoreError({
        code: "reviews_driver_unavailable",
        statusCode: 503,
      });
    return native;
  }
  async query(after: string, state?: string) {
    return this.native().aggregate([
      { $match: { family: { $gt: after }, ...(state ? { state } : {}) } },
      { $sort: { family: 1 } },
      { $limit: 25 },
      { $project: { _id: 0 } },
    ]);
  }
  async published(after: string, limit: number) {
    return this.native().aggregate([
      {
        $match: {
          id: { $gt: after },
          state: { $in: ["approved", "withdrawn"] },
        },
      },
      { $sort: { id: 1, versionSort: -1 } },
      { $group: { _id: "$id", release: { $first: "$$ROOT" } } },
      { $replaceRoot: { newRoot: "$release" } },
      { $match: { state: "approved" } },
      { $sort: { id: 1 } },
      { $limit: limit },
      { $project: { _id: 0 } },
    ]);
  }
  async decide(
    family: string,
    revision: number,
    decision: object,
    state: string,
  ) {
    const result = await this.native().updateOne(
      { family, revision, state: "pending" },
      { $set: { state, decision }, $inc: { revision: 1 } },
    );
    if (result.matchedCount !== 1)
      throw new StoreError({ code: "review_changed", statusCode: 409 });
  }
  async withdraw(family: string, revision: number, decision: object) {
    const result = await this.native().updateOne(
      { family, revision, state: { $in: ["pending", "approved", "rejected"] } },
      {
        $set: { state: "withdrawn", withdrawal: decision },
        $inc: { revision: 1 },
      },
    );
    if (result.matchedCount !== 1)
      throw new StoreError({ code: "review_changed", statusCode: 409 });
  }
}
