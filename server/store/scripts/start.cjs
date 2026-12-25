// Consumer startup policy; the generated Gen-Node bootstrap remains untouched.
const { readFileSync, statSync } = require("node:fs");
const { resolve } = require("node:path");
// Published Gen-Node 2.6 uses PWD for its runtime source discovery.
process.env.PWD = process.cwd();
if (process.env.NODE_ENV !== "production")
  throw new Error("production_environment_required");
if (Number(process.versions.node.split(".")[0]) !== 26)
  throw new Error("node_26_required");
const publicUrl = new URL(process.env.STORE_PUBLIC_URL || "");
if (
  publicUrl.protocol !== "https:" ||
  publicUrl.username ||
  publicUrl.password ||
  publicUrl.pathname !== "/" ||
  publicUrl.search ||
  publicUrl.hash
)
  throw new Error("https_public_origin_required");
if (!process.env.GEN_NODE_INSTANCE_KEY)
  throw new Error("unique_instance_key_required");
for (const name of [
  "GEN_ADMIN_SETUP_TOKEN",
  "GEN_ADMIN_MFA_ENROLLMENT_TOKEN",
  "GEN_NODE_STATE_KEY",
]) {
  const file = process.env[`${name}_FILE`];
  if (file) {
    const metadata = statSync(file);
    if (
      !metadata.isFile() ||
      (metadata.mode & 0o077) !== 0 ||
      metadata.size > 256
    )
      throw new Error("secret_file_permissions");
    process.env[name] = readFileSync(file, "utf8").trim();
  }
  if (!process.env[name] || process.env[name].length < 32)
    throw new Error("admin_provisioning_secret_required");
}
require(resolve("dist/gen-server.js"));
