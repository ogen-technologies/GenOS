import Gen from "@ogen-technologies/gen-node";
/** Global response logging policy, also in development. No identity is inferred. */
Gen.createMiddleware({
  type: "preload",
  order: 0,
  controller: async ({ gen, next }) => {
    gen.config.security.hideConsoleDatas = true;
    next();
  },
});
