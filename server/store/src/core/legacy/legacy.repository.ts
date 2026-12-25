import type { IDataRepository } from "@ogen-technologies/gen-node/data";
export class LegacyRepository {
  constructor(private readonly repository: IDataRepository) {}
  async batch(after: string) {
    if (after !== "" && !/^[a-f0-9]{64}$/.test(after))
      throw new Error("legacy_cursor_invalid");
    const native = this.repository.native as {
      aggregate: (pipeline: object[]) => Promise<Record<string, unknown>[]>;
    };
    if (typeof native?.aggregate !== "function")
      throw new Error("legacy_driver_unavailable");
    return native.aggregate([
      { $match: { artifact: { $gt: after, $regex: "^[a-f0-9]{64}$" } } },
      { $sort: { artifact: 1 } },
      { $limit: 8 },
      {
        $project: {
          _id: 0,
          id: 1,
          publisher: 1,
          artifact: 1,
          version: 1,
          state: 1,
          publishedBy: 1,
        },
      },
    ]);
  }
}
