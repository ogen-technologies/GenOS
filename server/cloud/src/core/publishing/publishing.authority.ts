import { readVerifiedSignedMicroserviceRequest } from "@ogen-technologies/gen-node/microservices";
import { CloudError } from "../../services/errors";
declare const brand: unique symbol;
export type StoreCaller = { readonly [brand]: true };
const callers = new WeakMap<object, string>();
export function storeCaller(
  request: object,
  allowed: readonly string[],
): StoreCaller {
  const signed = readVerifiedSignedMicroserviceRequest(
    request as Record<string, unknown>,
  );
  if (!signed || signed.version !== 2 || !allowed.includes(signed.serviceName))
    throw new CloudError("publishing_store_transport_required", 403);
  const proof = Object.freeze({}) as StoreCaller;
  callers.set(proof, signed.serviceName);
  return proof;
}
export function requireStoreCaller(proof: StoreCaller): string {
  const caller = callers.get(proof);
  if (!caller) throw new CloudError("publishing_store_transport_required", 403);
  return caller;
}
