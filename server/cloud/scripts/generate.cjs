const { generateProjectFiles } = require("@ogen-technologies/gen-node/autogen");
const result = generateProjectFiles({
  srcDir: "src",
  preferAliases: false,
  verifyConsumerInstallation: true,
});
if (
  result.modules !== 4 ||
  result.databases !== 2 ||
  result.sockets !== 1 ||
  result.redis !== 1
)
  throw new Error("cloud_generation_incomplete");
console.log(
  `Gen-Node Cloud: ${result.modules} modules, ${result.databases} databases`,
);
