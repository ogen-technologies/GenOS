// Local, explicit provisioning. Existing credentials are never replaced.
const { mkdirSync, writeFileSync } = require("node:fs");
const { randomBytes } = require("node:crypto");
const { resolve } = require("node:path");
const root = resolve(".private");
mkdirSync(root, { recursive: true, mode: 0o700 });
for (const [name, length, encoding] of [
  ["store.key", 64, null],
  ["node-state.key", 32, "hex"],
  ["admin-setup.token", 32, "hex"],
  ["admin-mfa-enrollment.token", 32, "hex"],
]) {
  const bytes = randomBytes(length);
  writeFileSync(
    resolve(root, name),
    encoding ? bytes.toString(encoding) : bytes,
    { mode: 0o600, flag: "wx" },
  );
  bytes.fill(0);
}
console.log(
  "Local secrets created with mode 0600. No credential has been printed.",
);
