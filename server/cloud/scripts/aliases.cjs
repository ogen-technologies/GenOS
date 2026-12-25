// The generator's @gen-node alias targets published entry points. Preserve bare
// package imports in emitted code; never bind the build to a node_modules path.
module.exports.default = ({ orig }) =>
  orig.replace(/(['"])@gen-node(?=\/|['"])/g, "$1@ogen-technologies/gen-node");
