import Gen from "@ogen-technologies/gen-node";
import { LegacyReleaseEntity } from "./legacy.entity";
import model from "./legacy.model";
import { LegacyRepository } from "./legacy.repository";
import {
  ServiceCore,
  ServiceCoreWithoutEntity,
} from "@ogen-technologies/gen-node/service";
/** Only migration orchestration reads this historical local owner. */
export class LegacyService extends ServiceCoreWithoutEntity {
  constructor(private readonly core: ServiceCore) {
    super();
  }
  batch = (after: string) =>
    new LegacyRepository(this.core.repository).batch(after);
}
export default Gen.createModuleService(
  "store",
  LegacyReleaseEntity,
  model,
  ({ service }) => new LegacyService(service),
);
