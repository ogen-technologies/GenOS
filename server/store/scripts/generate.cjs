const { generateProjectFiles } = require("@ogen-technologies/gen-node/autogen");
const result = generateProjectFiles({
  srcDir: "src",
  preferAliases: false,
  verifyConsumerInstallation: true,
});
if (result.modules !== 6 || result.databases !== 2 || result.redis !== 1)
  throw new Error("store_generation_incomplete");
console.log(
  `Gen-Node: ${result.modules} modules, ${result.databases} databases, ${result.redis} Redis`,
);
