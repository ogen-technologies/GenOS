import type { IDataRepository } from "@ogen-technologies/gen-node/data";
import type { Head } from "./system.entity";
import { canonical } from "./system.entity";
import { StoreError } from "../../services/errors";
type Native = {
  updateOne(filter: object, update: object): Promise<{ matchedCount: number }>;
};
/** Immutable receipts plus a compare-and-swap head. A losing writer cannot
 * replace metadata validated against an older rollback checkpoint. */
export class SystemRepository {
  constructor(private readonly data: IDataRepository) {}
  async head(target: string): Promise<Head | null> {
    return (await this.data.findOne({
      id: `head:${target}`,
      kind: "head",
    })) as Head | null;
  }
  async immutable(id: string, target: string, payload: object, actor: string) {
    const prior = await this.data.findOne({ id });
    if (prior) {
      if (canonical(prior.payload) !== canonical(payload))
        throw new StoreError({
          code: "system_release_immutable",
          statusCode: 409,
        });
      return;
    }
    try {
      await this.data.create({
        id,
        target,
        payload,
        actor,
        kind: "release",
        revision: 1,
      });
    } catch (error) {
      const concurrent = await this.data.findOne({ id });
      if (!concurrent || canonical(concurrent.payload) !== canonical(payload))
        throw error;
    }
  }
  async advance(
    target: string,
    prior: Head | null,
    payload: Head["payload"],
    actor: string,
  ) {
    const id = `head:${target}`;
    if (!prior) {
      try {
        await this.data.create({
          id,
          target,
          kind: "head",
          revision: 1,
          payload,
          actor,
        });
        return;
      } catch {
        throw new StoreError({ code: "system_head_changed", statusCode: 409 });
      }
    }
    const native = this.data.native as Native;
    const result = await native.updateOne(
      { id, kind: "head", revision: prior.revision },
      { $set: { payload, actor }, $inc: { revision: 1 } },
    );
    if (result.matchedCount !== 1)
      throw new StoreError({ code: "system_head_changed", statusCode: 409 });
  }
}
