const { lstatSync, readFileSync } = require("node:fs");
const { resolve } = require("node:path");
process.env.PWD = process.cwd();
if (process.env.NODE_ENV !== "production")
  throw new Error("production_environment_required");
require("@ogen-technologies/gen-node").Gen.utils.requireDotEnv();
if (Number(process.versions.node.split(".")[0]) !== 26)
  throw new Error("node_26_required");
const url = new URL(process.env.CLOUD_PUBLIC_URL || "");
if (
  url.protocol !== "https:" ||
  url.username ||
  url.password ||
  url.pathname !== "/" ||
  url.search ||
  url.hash
)
  throw new Error("https_public_origin_required");
if (!process.env.GEN_NODE_INSTANCE_KEY)
  throw new Error("unique_instance_key_required");
if (
  !["device-key", "hardware-only"].includes(process.env.CLOUD_REGISTRATION_MODE)
)
  throw new Error("explicit_registration_policy_required");
const file = process.env.GEN_NODE_STATE_KEY_FILE;
if (file) {
  const stat = lstatSync(file);
  if (!stat.isFile() || (stat.mode & 0o077) !== 0 || stat.size > 256)
    throw new Error("secret_file_permissions");
  process.env.GEN_NODE_STATE_KEY = readFileSync(file, "utf8").trim();
}
if (
  !process.env.GEN_NODE_STATE_KEY ||
  process.env.GEN_NODE_STATE_KEY.length < 32
)
  throw new Error("node_state_secret_required");
require(resolve("dist/gen-server.js"));
