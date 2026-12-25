const { mkdirSync, writeFileSync } = require("node:fs");
const { randomBytes } = require("node:crypto");
mkdirSync(".private", { recursive: true, mode: 0o700 });
const secret = randomBytes(32);
try {
  writeFileSync(".private/node-state.key", secret.toString("hex"), {
    mode: 0o600,
    flag: "wx",
  });
} finally {
  secret.fill(0);
}
console.log(
  "A private node-state key was created; no key was printed or replaced.",
);
