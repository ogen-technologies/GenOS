import Gen from "@ogen-technologies/gen-node";
export default Gen.createModuleEvents({
  list: [] as const,
  bootstrap: async ({ gen, signal, onShutdown }) => {
    await gen.push.service.start(signal);
    onShutdown(() => gen.push.service.shutdown());
  },
});
