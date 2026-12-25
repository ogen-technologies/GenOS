import { EntityCore } from "@ogen-technologies/gen-node/entity";
import type { VerifiedRelease } from "./package";
import { deriveCompatibility } from "./compatibility";
export class ReleaseEntity extends EntityCore {
  static fromVerified(
    release: VerifiedRelease,
    actor: string,
    state: "draft" | "published" = "published",
  ) {
    if (!actor) throw new Error("actor_required");
    return {
      id: release.id,
      architecture: release.manifest.target?.architecture ?? "aarch64",
      publisher: release.publisher,
      artifact: release.artifact,
      version: release.manifest.version,
      versionSort: release.manifest.version.padStart(20, "0"),
      name: release.manifest.name,
      bundle: release.manifest.bundle,
      manifest: release.manifest,
      ...(release.project ? { project: release.project } : {}),
      bytes: release.bytes,
      publishedBy: actor,
      state,
      revision: 1,
      compatibility: deriveCompatibility(release.manifest),
    };
  }
}
