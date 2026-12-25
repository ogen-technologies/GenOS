import { readFileSync, statSync } from "node:fs";
import { CloudError } from "./errors";
import { hex, origin } from "./validation";
export type Configuration = {
  audience: string;
  registrationMode: "device-key" | "hardware-only";
  hardware: Map<string, string>;
};
let retained: Configuration | undefined;
export function configuration(): Configuration {
  if (retained) return retained;
  const audience = origin(process.env.CLOUD_PUBLIC_URL ?? "");
  const mode = process.env.CLOUD_REGISTRATION_MODE;
  if (mode !== "device-key" && mode !== "hardware-only")
    throw new CloudError("cloud_registration_policy_required", 503);
  const hardware = new Map<string, string>();
  const file = process.env.CLOUD_TRUSTED_HARDWARE_FILE;
  if (file) {
    const meta = statSync(file);
    if (!meta.isFile() || (meta.mode & 0o077) !== 0 || meta.size > 65536)
      throw new CloudError("cloud_hardware_registry_permissions", 503);
    const values: unknown = JSON.parse(readFileSync(file, "utf8"));
    if (!Array.isArray(values) || values.length > 256)
      throw new CloudError("cloud_hardware_registry_invalid", 503);
    for (const value of values) {
      const device = hex(value.deviceId),
        fingerprint = hex(value.publicKeyDigest);
      if (hardware.has(device))
        throw new CloudError("cloud_hardware_registry_invalid", 503);
      hardware.set(device, fingerprint);
    }
  }
  return (retained = { audience, registrationMode: mode, hardware });
}
export const trustedHardware =
  (config: Configuration) => async (device: string, fingerprint: string) =>
    config.hardware.get(device) === fingerprint;
