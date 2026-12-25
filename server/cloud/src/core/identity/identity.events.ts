import Gen from "@ogen-technologies/gen-node";
export default Gen.createModuleEvents({
  list: [] as const,
  bootstrap: async ({ gen, onShutdown }) => {
    gen.config.security.hideConsoleDatas = true;
    onShutdown(() => gen.identity.service.shutdown());
  },
});
