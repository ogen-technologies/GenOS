import { CloudError } from "./errors";
export type Principal = {
  readonly account: string;
  readonly device: string;
  readonly session: string;
  readonly epoch: number;
};
declare const brand: unique symbol;
export type Authority = { readonly [brand]: true };
const grants = new WeakMap<object, Principal>();
const requests = new WeakMap<object, Authority>();
/** Only the identity owner calls this after authenticating the opaque token. */
export function authority(principal: Principal): Authority {
  const proof = Object.freeze({}) as Authority;
  grants.set(proof, Object.freeze({ ...principal }));
  return proof;
}
export function requireAuthority(proof: Authority): Principal {
  const value = grants.get(proof);
  if (!value) throw new CloudError("cloud_authentication_required", 401);
  return value;
}
export function bindRequest(request: object, proof: Authority): void {
  requests.set(request, proof);
}
export function routeAuthority(request: object): Authority {
  const proof = requests.get(request);
  if (!proof) throw new CloudError("cloud_authentication_required", 401);
  return proof;
}
