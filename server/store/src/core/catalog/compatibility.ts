import { StoreError } from "../../services/errors";
import type { Manifest } from "./package";
/** Projections derive from the canonical signed manifest and matching ELF.
 * Responsive is a declared ABI contract, never a device/UX certification. */
export interface Compatibility {
  version: 1;
  architecture: "aarch64" | "x86_64";
  binary: "ogen-elf64-v1";
  sceneAbi: 2 | 3 | 4 | 5 | 6;
  surfaces: readonly ("compact" | "windowed")[];
  adaptation: "host-scene" | "viewport-v1";
  viewport?: NonNullable<Manifest["target"]>["viewport"];
  requiredInputs?: number;
}
export interface CatalogueTarget {
  architecture: "aarch64" | "x86_64";
  sceneAbi: 2 | 3 | 4 | 5 | 6;
  surface: "compact" | "windowed";
  width: number;
  height: number;
  inputs: number;
}
export const DEFAULT_TARGET: CatalogueTarget = Object.freeze({
  architecture: "aarch64",
  sceneAbi: 4,
  surface: "compact",
  width: 480,
  height: 640,
  inputs: 1,
});
export function target(input: Partial<CatalogueTarget> = {}): CatalogueTarget {
  const value = { ...DEFAULT_TARGET, ...input };
  if (
    !["aarch64", "x86_64"].includes(value.architecture) ||
    ![2, 3, 4, 5, 6].includes(value.sceneAbi) ||
    !["compact", "windowed"].includes(value.surface) ||
    !Number.isInteger(value.width) ||
    value.width < 1 ||
    value.width > 1600 ||
    !Number.isInteger(value.height) ||
    value.height < 1 ||
    value.height > 1200 ||
    !Number.isInteger(value.inputs) ||
    value.inputs < 0 ||
    value.inputs > 7
  )
    throw new StoreError({ code: "target_invalid", statusCode: 400 });
  return value;
}
export function deriveCompatibility(manifest: Manifest): Compatibility {
  if (
    ![2, 3, 4, 5, 6].includes(manifest.abi) ||
    manifest.abi >= 5 !== Boolean(manifest.target)
  )
    throw new StoreError({ code: "target_unsupported", statusCode: 400 });
  return {
    version: 1,
    architecture: manifest.target?.architecture ?? "aarch64",
    binary: "ogen-elf64-v1",
    sceneAbi: manifest.abi,
    surfaces: manifest.target?.surfaces ?? ["compact", "windowed"],
    adaptation: manifest.target ? "viewport-v1" : "host-scene",
    ...(manifest.target
      ? {
          viewport: manifest.target.viewport,
          requiredInputs: manifest.target.requiredInputs,
        }
      : {}),
  };
}
export function compatible(
  record: Record<string, unknown>,
  selected: CatalogueTarget,
): boolean {
  const manifest = record.manifest as Manifest | undefined;
  if (!manifest) return false;
  const c = deriveCompatibility(manifest);
  return (
    c.architecture === selected.architecture &&
    c.sceneAbi <= selected.sceneAbi &&
    c.surfaces.includes(selected.surface) &&
    ((c.requiredInputs ?? 0) & ~selected.inputs) === 0 &&
    (!c.viewport ||
      (selected.width >= c.viewport.minWidth &&
        selected.height >= c.viewport.minHeight &&
        (selected.surface === "windowed" ||
          (selected.width <= c.viewport.maxWidth &&
            selected.height <= c.viewport.maxHeight))))
  );
}
