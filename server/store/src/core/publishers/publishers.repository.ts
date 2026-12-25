import type { IDataRepository } from "@ogen-technologies/gen-node/data";
import { StoreError } from "../../services/errors";
export class PublishersRepository {
  constructor(private readonly repository: IDataRepository) {}
  async pending(after: string) {
    const native = this.repository.native as {
      aggregate(pipeline: object[]): Promise<Record<string, unknown>[]>;
    };
    if (typeof native?.aggregate !== "function")
      throw new StoreError({
        code: "publisher_driver_required",
        statusCode: 503,
      });
    return native.aggregate([
      {
        $match: {
          enabled: false,
          approvalState: "pending",
          ownerAccount: { $exists: true },
          fingerprint: { $gt: after },
        },
      },
      { $sort: { fingerprint: 1 } },
      { $limit: 17 },
      {
        $project: {
          _id: 0,
          fingerprint: 1,
          publicKey: 1,
          label: 1,
          ownerAccount: 1,
          ownerKeyId: 1,
          ownerKeyVersion: 1,
        },
      },
    ]);
  }
  async bindOwner(
    fingerprint: string,
    previous: Record<string, unknown>,
    owner: object,
  ) {
    const native = this.repository.native as {
      updateOne(
        filter: object,
        update: object,
      ): Promise<{ matchedCount: number }>;
    };
    if (typeof native?.updateOne !== "function")
      throw new StoreError({
        code: "publisher_driver_required",
        statusCode: 503,
      });
    const result = await native.updateOne(
      {
        fingerprint,
        ownerAccount: previous.ownerAccount ?? { $exists: false },
        ownerKeyVersion: previous.ownerKeyVersion ?? { $exists: false },
      },
      { $set: owner },
    );
    if (result.matchedCount !== 1)
      throw new StoreError({
        code: "publisher_owner_changed",
        statusCode: 409,
      });
  }
}
