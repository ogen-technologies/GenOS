import { StoreError } from "../../services/errors";
import {
  CloudPublishingClient,
  type PublisherGrant,
  type Operation,
  type Admission,
} from "./publishing.client";
declare const brand: unique symbol;
export type PublisherAuthority = { readonly [brand]: true };
type Proof = {
  client: CloudPublishingClient;
  token: string;
  grant: PublisherGrant;
  admission?: Admission;
};
const proofs = new WeakMap<object, Proof>(),
  requests = new WeakMap<object, PublisherAuthority>();
export async function verifyPublisherBearer(
  request: object,
  token: string,
  client: CloudPublishingClient,
): Promise<boolean> {
  const grant = await client.resolve(token),
    proof = Object.freeze({}) as PublisherAuthority;
  proofs.set(proof, {
    client,
    token,
    grant: Object.freeze({
      ...grant,
      operations: Object.freeze([
        ...grant.operations,
      ]) as unknown as Operation[],
    }),
  });
  requests.set(request, proof);
  return true;
}
export function publisherAuthority(request: object): PublisherAuthority {
  const proof = requests.get(request);
  if (!proof)
    throw new StoreError({
      code: "publishing_authentication_required",
      statusCode: 401,
    });
  return proof;
}
export function publisherClaims(
  proof: PublisherAuthority,
  operation: Operation,
): PublisherGrant {
  const current = proofs.get(proof);
  if (
    !current ||
    current.grant.expiresAt <= current.client.clock() ||
    !current.grant.operations.includes(operation)
  )
    throw new StoreError({
      code: "publishing_operation_forbidden",
      statusCode: 403,
    });
  return current.grant;
}
export async function admitPublisher(
  proof: PublisherAuthority,
  operation: Operation,
  operationId: string,
  digest: string,
): Promise<void> {
  const grant = publisherClaims(proof, operation),
    current = proofs.get(proof)!;
  current.admission = await current.client.admit(
    current.token,
    grant,
    operation,
    operationId,
    digest,
  );
  checkAdmission(proof, operation, operationId, digest);
}
export async function revalidatePublisher(
  proof: PublisherAuthority,
  operation: Operation,
): Promise<void> {
  const grant = publisherClaims(proof, operation),
    current = proofs.get(proof)!;
  const refreshed = await current.client.resolve(current.token);
  if (
    refreshed.account !== grant.account ||
    refreshed.publisher !== grant.publisher ||
    refreshed.epoch !== grant.epoch ||
    refreshed.keyId !== grant.keyId ||
    refreshed.keyVersion !== grant.keyVersion ||
    refreshed.grantId !== grant.grantId ||
    refreshed.expiresAt !== grant.expiresAt ||
    !refreshed.operations.includes(operation)
  )
    throw new StoreError({ code: "publishing_grant_changed", statusCode: 403 });
}
export function checkAdmission(
  proof: PublisherAuthority,
  operation: Operation,
  operationId: string,
  digest: string,
): void {
  publisherClaims(proof, operation);
  const current = proofs.get(proof)!,
    a = current.admission;
  if (
    !a ||
    a.operation !== operation ||
    a.operationId !== operationId ||
    a.digest !== digest ||
    a.expiresAt <= current.client.clock()
  )
    throw new StoreError({
      code: "publishing_admission_required",
      statusCode: 403,
    });
}
