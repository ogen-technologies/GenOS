import Gen from "@ogen-technologies/gen-node";
import model from "./publishers.model";
import {
  ServiceCore,
  ServiceCoreWithoutEntity,
} from "@ogen-technologies/gen-node/service";
import { StoreError } from "../../services/errors";
import { PublisherEntity } from "./publishers.entity";
import { requireAuthority, type Authority } from "../../services/authority";
import {
  admitPublisher,
  checkAdmission,
  publisherClaims,
  type PublisherAuthority,
} from "../publishing/publishing.authority";
import { digest, type Operation } from "../publishing/publishing.client";
import { PublishersRepository } from "./publishers.repository";
export class PublishersService extends ServiceCoreWithoutEntity {
  constructor(private readonly core: ServiceCore) {
    super();
  }
  authorize = async (fingerprint: string): Promise<void> => {
    const record = await this.core.repository.findOne({
      fingerprint,
      enabled: true,
    });
    if (
      !record ||
      (record.approvalState !== undefined &&
        record.approvalState !== "approved")
    )
      throw new StoreError({ code: "publisher_unapproved", statusCode: 403 });
  };
  authorizeOwned = async (
    proof: PublisherAuthority,
    operation: Operation,
    enabled = true,
  ) => {
    const grant = publisherClaims(proof, operation);
    const row = await this.core.repository.findOne({
      fingerprint: grant.publisher,
      ownerAccount: grant.account,
      ownerKeyId: grant.keyId,
      ownerKeyVersion: grant.keyVersion,
      ...(enabled ? { enabled: true } : {}),
    });
    if (
      !row ||
      (enabled &&
        row.approvalState !== undefined &&
        row.approvalState !== "approved")
    )
      throw new StoreError({
        code: "publisher_owner_unapproved",
        statusCode: 403,
      });
    return row;
  };
  enroll = async (proof: PublisherAuthority, operationId: string) => {
    const grant = publisherClaims(proof, "enroll"),
      record = PublisherEntity.validate(grant.publicKey, grant.label);
    const previous = await this.core.repository.findOne({
      fingerprint: record.fingerprint,
    });
    if (previous?.ownerAccount && previous.ownerAccount !== grant.account)
      throw new StoreError({
        code: "publisher_already_owned",
        statusCode: 409,
      });
    const binding = digest({
      publisher: grant.publisher,
      keyId: grant.keyId,
      keyVersion: grant.keyVersion,
    });
    await admitPublisher(proof, "enroll", operationId, binding);
    const owner = {
      ownerAccount: grant.account,
      ownerKeyId: grant.keyId,
      ownerKeyVersion: grant.keyVersion,
    };
    checkAdmission(proof, "enroll", operationId, binding);
    if (previous)
      await new PublishersRepository(this.core.repository).bindOwner(
        record.fingerprint,
        previous,
        owner,
      );
    else {
      try {
        await this.core.repository.create({
          ...record,
          ...owner,
          enabled: false,
          approvalState: "pending",
        });
      } catch (error) {
        const current = await this.core.repository.findOne({
          fingerprint: record.fingerprint,
        });
        if (
          !current ||
          current.ownerAccount !== grant.account ||
          current.ownerKeyId !== grant.keyId ||
          current.ownerKeyVersion !== grant.keyVersion
        )
          throw error;
      }
    }
    const current = await this.authorizeOwned(proof, "enroll", false);
    return {
      publisher: grant.publisher,
      approved: current.enabled === true,
      keyVersion: grant.keyVersion,
    };
  };
  pending = async (after: string, authority: Authority) => {
    requireAuthority(authority, "publishers");
    if (after !== "" && !/^[a-f0-9]{64}$/.test(after))
      throw new StoreError({
        code: "publisher_cursor_invalid",
        statusCode: 400,
      });
    const rows = await new PublishersRepository(this.core.repository).pending(
      after,
    );
    return {
      items: rows.slice(0, 16),
      next: rows.length > 16 ? rows[15]!.fingerprint : null,
    };
  };
  approve = async (
    publicKey: string,
    label: string,
    authority: Authority,
    revalidate?: () => Promise<Authority>,
  ) => {
    const actor = requireAuthority(authority, "publishers");
    const record = PublisherEntity.validate(publicKey, label);
    const previous = await this.core.repository.findOne({
      fingerprint: record.fingerprint,
    });
    if (revalidate) requireAuthority(await revalidate(), "publishers");
    if (previous)
      await this.core.repository.updateOne(
        { fingerprint: record.fingerprint },
        {
          ...record,
          enabled: true,
          approvalState: "approved",
          approvedBy: actor,
        },
      );
    else
      await this.core.repository.create({
        ...record,
        enabled: true,
        approvalState: "approved",
        approvedBy: actor,
      });
    return { fingerprint: record.fingerprint, label: record.label };
  };
  revoke = async (fingerprint: string, authority: Authority) => {
    const actor = requireAuthority(authority, "publishers");
    if (!/^[a-f0-9]{64}$/.test(fingerprint))
      throw new StoreError({ code: "publisher_invalid", statusCode: 400 });
    await this.core.repository.updateOne(
      { fingerprint },
      { enabled: false, approvalState: "revoked", approvedBy: actor },
    );
    return { revoked: true };
  };
}

export default Gen.createModuleService(
  "store",
  PublisherEntity,
  model,
  ({ service }) => new PublishersService(service),
);
