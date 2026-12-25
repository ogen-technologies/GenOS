import Gen, { errorResponse } from "@ogen-technologies/gen-node";
import { routeAuthority } from "../../../services/authority";
import { StoreError } from "../../../services/errors";
import { target } from "../compatibility";
Gen.createRouteController<"GET", { query: { artifact: string } }, object>(
  "GET",
  {
    path: { url: "/candidate" },
    contract: {
      operationId: "store.release.candidate",
      exposure: "admin",
      auth: "admin",
      capabilities: ["store.releases.stage"],
      timeoutMs: 5000,
      request: {
        query: {
          type: "object",
          required: ["artifact"],
          additionalProperties: false,
          properties: {
            artifact: { type: "string", pattern: "^[a-f0-9]{64}$" },
          },
        },
      },
    },
    controller: async ({ gen, request, response }) => {
      try {
        return response.exec(
          await gen.catalog.service.candidate(
            request.query.artifact,
            routeAuthority(request, "releases-stage"),
          ),
        );
      } catch (error) {
        return errorResponse({
          request,
          response,
          error: StoreError.normalize(error, "candidate"),
        });
      }
    },
  },
);
Gen.createRouteController<
  "GET",
  {
    query: {
      after?: string;
      architecture?: "aarch64" | "x86_64";
      sceneAbi?: "2" | "3" | "4" | "5" | "6";
      width?: string;
      height?: string;
      inputs?: string;
      surface?: "compact" | "windowed";
    };
  },
  object
>("GET", {
  path: { url: "/v1" },
  contract: {
    operationId: "store.catalogue.list",
    exposure: "public",
    auth: "anonymous",
    timeoutMs: 5000,
    request: {
      query: {
        type: "object",
        additionalProperties: false,
        properties: {
          after: { type: "string", pattern: "^[a-f0-9]{64}$" },
          architecture: { type: "string", enum: ["aarch64", "x86_64"] },
          sceneAbi: { type: "string", enum: ["2", "3", "4", "5", "6"] },
          surface: { type: "string", enum: ["compact", "windowed"] },
          width: { type: "string", pattern: "^[1-9][0-9]{0,3}$" },
          height: { type: "string", pattern: "^[1-9][0-9]{0,3}$" },
          inputs: { type: "string", pattern: "^[0-7]$" },
        },
      },
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.catalog.service.list(
          request.query.after ?? "",
          24,
          target({
            ...(request.query.width
              ? { width: Number(request.query.width) }
              : {}),
            ...(request.query.height
              ? { height: Number(request.query.height) }
              : {}),
            ...(request.query.inputs
              ? { inputs: Number(request.query.inputs) }
              : {}),
            ...(request.query.architecture
              ? { architecture: request.query.architecture }
              : {}),
            ...(request.query.sceneAbi
              ? {
                  sceneAbi: Number(request.query.sceneAbi) as 2 | 3 | 4 | 5 | 6,
                }
              : {}),
            ...(request.query.surface
              ? { surface: request.query.surface }
              : {}),
          }),
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: StoreError.normalize(error, "catalog"),
      });
    }
  },
});

Gen.createRouteController<
  "POST",
  { body: { package: string } },
  { id: string; artifact: string }
>("POST", {
  path: { url: "/draft" },
  contract: {
    operationId: "store.release.stage",
    exposure: "admin",
    auth: "admin",
    capabilities: ["store.releases.stage"],
    timeoutMs: 125000,
    requestBodyPolicy: { mode: "json", maxBytes: 3 * 1024 * 1024 },
    request: {
      body: {
        type: "object",
        required: ["package"],
        additionalProperties: false,
        properties: {
          package: { type: "string", minLength: 16, maxLength: 2796204 },
        },
      },
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.catalog.service.stage(
          request.body.package,
          routeAuthority(request, "releases-stage"),
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: StoreError.normalize(error, "stage"),
      });
    }
  },
});
Gen.createRouteController<
  "POST",
  { body: { artifact: string } },
  { id: string; artifact: string }
>("POST", {
  path: { url: "/publish-draft" },
  contract: {
    operationId: "store.release.publish-draft",
    exposure: "admin",
    auth: "admin",
    capabilities: ["store.releases.publish"],
    timeoutMs: 125000,
    requestBodyPolicy: { mode: "json", maxBytes: 1024 },
    request: {
      body: {
        type: "object",
        required: ["artifact"],
        additionalProperties: false,
        properties: { artifact: { type: "string", pattern: "^[a-f0-9]{64}$" } },
      },
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.catalog.service.publishDraft(
          request.body.artifact,
          routeAuthority(request, "releases"),
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: StoreError.normalize(error, "publish"),
      });
    }
  },
});
Gen.createRouteController<
  "POST",
  { body: { artifact: string } },
  { artifact: string; withdrawn: boolean }
>("POST", {
  path: { url: "/withdraw" },
  contract: {
    operationId: "store.release.withdraw",
    exposure: "admin",
    auth: "admin",
    capabilities: ["store.releases.withdraw"],
    timeoutMs: 5000,
    requestBodyPolicy: { mode: "json", maxBytes: 1024 },
    request: {
      body: {
        type: "object",
        required: ["artifact"],
        additionalProperties: false,
        properties: { artifact: { type: "string", pattern: "^[a-f0-9]{64}$" } },
      },
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.catalog.service.withdraw(
          request.body.artifact,
          routeAuthority(request, "releases-withdraw"),
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: StoreError.normalize(error, "withdraw"),
      });
    }
  },
});
Gen.createRouteController<"GET", { query: { artifact: string } }, Buffer>(
  "GET",
  {
    path: { url: "/artifact" },
    contract: {
      operationId: "store.artifact.download",
      exposure: "public",
      auth: "anonymous",
      timeoutMs: 125000,
      request: {
        query: {
          type: "object",
          required: ["artifact"],
          additionalProperties: false,
          properties: {
            artifact: { type: "string", pattern: "^[a-f0-9]{64}$" },
          },
        },
      },
    },
    controller: async ({ gen, request, response }) => {
      try {
        const bytes = await gen.catalog.service.download(
          request.query.artifact,
        );
        response.setHeader("Content-Type", "application/vnd.ogen.application");
        response.setHeader("Content-Length", bytes.length);
        response.setHeader("X-Content-Type-Options", "nosniff");
        return response.send(bytes);
      } catch (error) {
        return errorResponse({
          request,
          response,
          error: StoreError.normalize(error, "download"),
        });
      }
    },
  },
);
Gen.createRouteController<
  "POST",
  { body: { package: string } },
  { id: string; artifact: string }
>("POST", {
  path: { url: "/publish" },
  contract: {
    operationId: "store.release.publish",
    exposure: "admin",
    auth: "admin",
    capabilities: ["store.releases.publish"],
    timeoutMs: 125000,
    requestBodyPolicy: { mode: "json", maxBytes: 3 * 1024 * 1024 },
    request: {
      body: {
        type: "object",
        required: ["package"],
        additionalProperties: false,
        properties: {
          package: { type: "string", minLength: 16, maxLength: 2796204 },
        },
      },
    },
  },
  controller: async ({ gen, request, response }) => {
    try {
      return response.exec(
        await gen.catalog.service.publish(
          request.body.package,
          routeAuthority(request, "releases"),
        ),
      );
    } catch (error) {
      return errorResponse({
        request,
        response,
        error: StoreError.normalize(error, "catalog"),
      });
    }
  },
});
