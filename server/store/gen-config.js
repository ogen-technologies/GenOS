const { Gen } = require("@ogen-technologies/gen-node");
exports.GEN_BEHAVIOR = Gen.SERVER_TYPES.MONOLITH;
exports.GEN_ENGINE_ROUTER = Gen.ROUTER_TYPES.EXPRESS;
// TLS terminates at the explicitly trusted ingress; the API port is internal.
exports.GEN_TRUST_PROXY = "loopback";
exports.GEN_NODE = {
  database: "gen_core",
  coreDatabaseId: "gen_core",
  registryDriven: true,
  serviceKey: "ogen-store",
  instanceKey: process.env.GEN_NODE_INSTANCE_KEY,
  publicBaseUrl: process.env.STORE_PUBLIC_URL,
  localStatePath: ".private/node-state.json",
  transport: {
    envelopeVersion: 2,
    allowLegacyV1: false,
    requireTargetAudience: true,
    requireDistributedNonce: true,
  },
  compatibility: {
    mode: "enforce",
    requiredCapabilities: ["integrity.admission.strict.v1"],
    blockUnknown: true,
  },
  integrity: { mode: "enforce" },
  accessPolicies: { mode: "strict" },
  secrets: { requireEncryptedState: true, keyEnv: "GEN_NODE_STATE_KEY" },
  health: { probeTimeoutMs: 10000, exposeDetails: false },
};
exports.GEN_ADMIN = {
  enabled: true,
  path: "/_gen-admin",
  application: {
    key: "APP_STORE_ADMIN",
    uid: "ogen-store-admin-v1",
    domains: process.env.STORE_PUBLIC_URL ? [process.env.STORE_PUBLIC_URL] : [],
  },
  auth: {
    publicOrigin: process.env.STORE_PUBLIC_URL,
    setupTokenEnv: "GEN_ADMIN_SETUP_TOKEN",
    sessionCookieSameSite: "strict",
    bindUserAgent: true,
    sessionTtlMs: 8 * 60 * 60 * 1000,
    rateLimit: {
      redisId: "security",
      maxLoginAttempts: 8,
      maxPasswordConcurrency: 2,
      maxPasswordQueue: 4,
    },
    mfa: {
      required: true,
      type: "totp",
      enrollmentTokenEnv: "GEN_ADMIN_MFA_ENROLLMENT_TOKEN",
    },
  },
  models: {
    deny: [
      "store_publishers",
      "store_releases",
      "store_releases_0309",
      "store_release_artifacts_v2",
      "store_release_families_v1",
      "system_releases_v1",
    ],
  },
  project: {
    name: "ogen-store",
    label: "G-Store",
    runtimeService: "ogen-store",
  },
};
exports.GEN_ROLES = {
  enabled: true,
  database: "gen_core",
  capabilities: [
    {
      application: "global",
      source: "ogen-store",
      label: "G-Store",
      flags: [
        ...["read", "approve", "reject"].map((name) => ({
          path: `store.reviews.${name}`,
          label: `Store review ${name}`,
          risk: name === "read" ? "low" : "high",
          defaultValue: false,
        })),
        {
          path: "store.releases.migrate",
          label: "Importer les publications historiques pour revue",
          risk: "critical",
          defaultValue: false,
        },
        {
          path: "system.releases.publish",
          label: "Publier une version système signée",
          risk: "critical",
          defaultValue: false,
        },
        {
          path: "system.releases.promote",
          label: "Promouvoir une version système",
          risk: "critical",
          defaultValue: false,
        },
        {
          path: "system.releases.withdraw",
          label: "Retirer une version système",
          risk: "critical",
          defaultValue: false,
        },
        {
          path: "store.publishers.manage",
          label: "Approuver ou révoquer les éditeurs",
          risk: "critical",
          defaultValue: false,
        },
        {
          path: "store.releases.stage",
          label: "Préparer un candidat applicatif signé",
          risk: "high",
          defaultValue: false,
        },
        {
          path: "store.releases.publish",
          label: "Publier des versions signées",
          risk: "high",
          defaultValue: false,
        },
        {
          path: "store.releases.withdraw",
          label: "Retirer une version applicative",
          risk: "high",
          defaultValue: false,
        },
      ],
    },
  ],
};
exports.GEN_APPLICATIONS = {
  enabled: true,
  database: "gen_core",
  bootstrap: [
    {
      key: "APP_STORE_OS",
      uid: "ogen-os-store-v1",
      label: "OGEN OS Store",
      enabled: true,
      domains: process.env.STORE_PUBLIC_URL
        ? [process.env.STORE_PUBLIC_URL]
        : [],
    },
    {
      key: "APP_STORE_REVIEWER",
      uid: "ogen-store-reviewer-v1",
      label: "Store Review",
      enabled: true,
      domains: process.env.STORE_PUBLIC_URL
        ? [process.env.STORE_PUBLIC_URL]
        : [],
    },
  ],
};
