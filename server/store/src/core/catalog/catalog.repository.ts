import type { IDataRepository } from "@ogen-technologies/gen-node/data";
import { StoreError } from "../../services/errors";
type AggregateModel = {
  aggregate: (
    pipeline: Record<string, unknown>[],
  ) => Promise<Record<string, unknown>[]>;
  updateOne: (
    filter: object,
    update: object,
  ) => Promise<{ matchedCount: number }>;
};
/** Driver operations stay in this adapter; no request supplies Mongo operators. */
export class CatalogueRepository {
  constructor(private readonly repository: IDataRepository) {}
  async page(after: string, limit: number) {
    if (after !== "" && !/^[a-f0-9]{64}$/.test(after))
      throw new Error("cursor_invalid");
    if (!Number.isInteger(limit) || limit < 1 || limit > 32)
      throw new Error("page_invalid");
    const model = this.repository.native as AggregateModel;
    if (typeof model?.aggregate !== "function")
      throw new Error("catalogue_driver_unsupported");
    return await model.aggregate([
      // Drafts never replace a live release. A withdrawn latest version does:
      // group before excluding it so discovery cannot silently downgrade.
      { $match: { id: { $gt: after }, state: { $ne: "draft" } } },
      { $sort: { id: 1, versionSort: -1 } },
      { $group: { _id: "$id", release: { $first: "$$ROOT" } } },
      { $replaceRoot: { newRoot: "$release" } },
      { $match: { state: { $ne: "withdrawn" } } },
      { $sort: { id: 1 } },
      { $limit: limit },
      {
        $project: {
          _id: 0,
          id: 1,
          publisher: 1,
          artifact: 1,
          name: 1,
          bundle: 1,
          version: 1,
          manifest: 1,
          bytes: 1,
          compatibility: 1,
        },
      },
      // Discovery uses the locally verified installed package. Repeating every
      // action schema in a page could exceed the native catalogue's 64 KiB cap.
      { $project: { "manifest.integration.actions": 0 } },
    ]);
  }

  async transition(
    record: Record<string, unknown>,
    state: "published" | "withdrawn",
    actor: string,
  ): Promise<void> {
    const current = record.state ?? "published";
    if (!["draft", "published", "withdrawn"].includes(String(current)))
      throw new StoreError({ code: "release_state_invalid", statusCode: 503 });
    if (
      (current === "withdrawn" && current !== state) ||
      (state === "published" && current !== "draft" && current !== state)
    )
      throw new StoreError({ code: "release_withdrawn", statusCode: 409 });
    const model = this.repository.native as AggregateModel;
    if (typeof model?.updateOne !== "function")
      throw new Error("catalogue_driver_unsupported");
    const result = await model.updateOne(
      {
        artifact: record.artifact,
        state: record.state === undefined ? { $exists: false } : current,
        revision:
          record.revision === undefined ? { $exists: false } : record.revision,
      },
      {
        $set: {
          state,
          ...(state === "withdrawn"
            ? { withdrawnBy: actor }
            : { publishedBy: actor }),
        },
        $inc: { revision: 1 },
      },
    );
    if (result.matchedCount !== 1)
      throw new StoreError({ code: "release_changed", statusCode: 409 });
  }
}
