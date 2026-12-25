const { Gen } = require("@ogen-technologies/gen-node");
exports.GEN_BEHAVIOR = Gen.SERVER_TYPES.MONOLITH;
exports.GEN_ENGINE_ROUTER = Gen.ROUTER_TYPES.EXPRESS;
exports.GEN_TRUST_PROXY = "loopback";
exports.GEN_NODE = {
  database: "gen_core",
  coreDatabaseId: "gen_core",
  registryDriven: true,
  serviceKey: "ogen-cloud",
  instanceKey: process.env.GEN_NODE_INSTANCE_KEY,
  publicBaseUrl: process.env.CLOUD_PUBLIC_URL,
  localStatePath: ".private/node-state.json",
  transport: {
    envelopeVersion: 2,
    allowLegacyV1: false,
    requireTargetAudience: true,
    requireDistributedNonce: true,
  },
  http: {
    endpoints: Object.fromEntries(
      ["introspect", "admit"].map((name) => [
        `publisher${name === "admit" ? "Admit" : "Introspect"}`,
        {
          method: "POST",
          path: `/publishing/${name}`,
          timeoutMs: 5000,
          requestBodyPolicy: { mode: "json", maxBytes: 4096 },
          responsePolicy: {
            mode: "buffered",
            maxBytes: 16384,
            maxDurationMs: 5000,
          },
        },
      ]),
    ),
  },
  compatibility: {
    mode: "enforce",
    requiredCapabilities: ["integrity.admission.strict.v1"],
    blockUnknown: true,
  },
  integrity: { mode: "enforce" },
  accessPolicies: { mode: "strict" },
  secrets: { requireEncryptedState: true, keyEnv: "GEN_NODE_STATE_KEY" },
  health: {
    probeTimeoutMs: 10000,
    exposeDetails: false,
    probes: [
      {
        name: "cloud-identity-storage-crypto",
        critical: true,
        startup: true,
        probe: async ({ gen }) => gen.identity.service.readiness(),
      },
      {
        name: "cloud-push-watch",
        critical: true,
        startup: false,
        probe: async ({ gen }) => gen.push.service.readiness(),
      },
    ],
  },
};
// Business data cannot be read or changed through generated Admin CRUD.
exports.GEN_ADMIN = { enabled: false };
// The application context is an explicit origin boundary, never an account
// credential. The native Cloud bearer/proof contracts still authorize each
// operation independently after this framework admission.
exports.GEN_APPLICATIONS = {
  enabled: true,
  database: "gen_core",
  bootstrap: [
    {
      key: "APP_CLOUD_OS",
      uid: "ogen-os-cloud-v1",
      label: "OGEN OS Cloud",
      enabled: true,
      domains: process.env.CLOUD_PUBLIC_URL
        ? [process.env.CLOUD_PUBLIC_URL]
        : [],
    },
  ],
};
exports.GEN_ROLES = { enabled: false };
