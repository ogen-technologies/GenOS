import Gen from "@ogen-technologies/gen-node";
import { ServiceCoreWithoutEntity } from "@ogen-technologies/gen-node/service";
import type { PublisherAuthority } from "./publishing.authority";
import type { PublishersService } from "../publishers/publishers.service";
import type { CatalogueService } from "../catalog/catalog.service";
import type { ReviewsService } from "../reviews/reviews.service";
import { StoreError } from "../../services/errors";
/** Business ports remain separate from native Admin publication/review. */
export class PublishingService extends ServiceCoreWithoutEntity {
  constructor(
    private readonly publishers: () => PublishersService,
    private readonly catalog: () => CatalogueService,
    private readonly reviews: () => ReviewsService,
  ) {
    super();
  }
  enroll = (proof: PublisherAuthority, operationId: string) =>
    this.publishers().enroll(proof, operationId);
  validatePackage = (proof: PublisherAuthority, encoded: string) =>
    this.catalog().validatePublisher(encoded, proof);
  stagePackage = (
    proof: PublisherAuthority,
    operationId: string,
    encoded: string,
  ) => this.catalog().stagePublisher(encoded, proof, operationId);
  submitFamily = (
    proof: PublisherAuthority,
    operationId: string,
    artifacts: string[],
  ) => this.reviews().submitPublisher(artifacts, proof, operationId);
  reconcile = async (proof: PublisherAuthority, artifact: string) => {
    try {
      return await this.reviews().reconcilePublisher(artifact, proof);
    } catch (error) {
      if (
        !(error instanceof StoreError) ||
        error.code !== "review_missing" ||
        error.statusCode !== 404
      )
        throw error;
      // A staged artifact is observable independently of a lost submit reply.
      // This is a snapshot, never permission to repeat an uncertain mutation.
      return this.catalog().publisherCandidate(artifact, proof);
    }
  };
  candidate = (proof: PublisherAuthority, artifact: string) =>
    this.catalog().publisherCandidate(artifact, proof);
  withdrawOwned = (
    proof: PublisherAuthority,
    operationId: string,
    artifact: string,
  ) => this.reviews().withdrawPublisher(artifact, proof, operationId);
}
export default Gen.createModuleService(
  ({ gen }) =>
    new PublishingService(
      () => gen.publishers.service,
      () => gen.catalog.service,
      () => gen.reviews.service,
    ),
);
