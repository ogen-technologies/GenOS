import Gen from "@ogen-technologies/gen-node";
import { readVerifiedAdminRouteActor } from "@ogen-technologies/gen-node/admin-auth";
import { StoreError } from "./errors";
type Permission =
  | "reviews-read"
  | "reviews-approve"
  | "reviews-reject"
  | "releases-migrate"
  | "publishers"
  | "releases"
  | "releases-stage"
  | "releases-withdraw"
  | "system-publish"
  | "system-promote"
  | "system-withdraw";
declare const brand: unique symbol;
export type Authority = { readonly [brand]: true };
const proofs = new WeakMap<object, { actor: string; permission: Permission }>();
/** Called only by the route after Gen-Node has enforced its capability contract.
 * Proofs cannot be serialized into an RPC call or forged from an actor string. */
export function routeAuthority(
  request: object,
  permission: Permission,
): Authority {
  const actor = readVerifiedAdminRouteActor(request);
  if (!actor) throw new StoreError({ code: "actor_required", statusCode: 403 });
  const proof = Object.freeze({}) as Authority;
  proofs.set(proof, { actor, permission });
  return proof;
}
export function requireAuthority(
  proof: Authority,
  permission: Permission,
): string {
  const verified = proofs.get(proof);
  if (!verified || verified.permission !== permission)
    throw new StoreError({ code: "actor_required", statusCode: 403 });
  return verified.actor;
}

const capability: Record<Permission, string> = {
  publishers: "store.publishers.manage",
  releases: "store.releases.publish",
  "releases-stage": "store.releases.stage",
  "releases-withdraw": "store.releases.withdraw",
  "system-publish": "system.releases.publish",
  "system-promote": "system.releases.promote",
  "system-withdraw": "system.releases.withdraw",
  "reviews-read": "store.reviews.read",
  "reviews-approve": "store.reviews.approve",
  "reviews-reject": "store.reviews.reject",
  "releases-migrate": "store.releases.migrate",
};
/** Dynamic decisions are checked against current native roles, never a browser
 * capability mirror. Existing static routes retain their contract gates. */
export async function currentAuthority(
  request: object,
  permission: Permission,
): Promise<Authority> {
  const { authenticateAdminRoute } =
    await import("@ogen-technologies/gen-node/admin-auth");
  const actor = await authenticateAdminRoute(request);
  if (!actor) throw new StoreError({ code: "actor_required", statusCode: 401 });
  const flags = await Gen.node.roles.service.resolveUserFlags(actor, {
    application: "global",
  });
  const allowed = capability[permission]
    .split(".")
    .reduce<unknown>(
      (v, key) =>
        v && typeof v === "object"
          ? (v as Record<string, unknown>)[key]
          : undefined,
      flags,
    );
  if (
    (flags.security as Record<string, unknown> | undefined)?.superAdmin !==
      true &&
    allowed !== true
  )
    throw new StoreError({ code: "review_forbidden", statusCode: 403 });
  return routeAuthority(request, permission);
}
