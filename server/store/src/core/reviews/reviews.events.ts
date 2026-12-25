import Gen from "@ogen-technologies/gen-node";
import { reviewerPortal } from "./portal";
/** Mount only the public document before the API middleware. Business APIs
 * retain the complete framework admission/authentication chain. */
export default Gen.createModuleEvents({
  list: [] as const,
  bootstrap: () => {
    const origin = process.env.STORE_PUBLIC_URL;
    if (!origin) {
      if (process.env.NODE_ENV === "production")
        throw new Error("reviewer_origin_required");
      return;
    }
    const page = reviewerPortal({
      origin,
      applicationUid: "ogen-store-reviewer-v1",
      authPath: "/_gen-admin/auth",
    });
    Gen.server.get("/store-review/", (_request, response) => {
      response.setHeader("Cache-Control", "no-store");
      response.setHeader("Content-Security-Policy", page.csp);
      response.setHeader("Referrer-Policy", "same-origin");
      response.setHeader("X-Content-Type-Options", "nosniff");
      response.type("html").send(page.html);
    });
  },
});
