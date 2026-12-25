/** One verified public WASM instance per Node test realm. Reusing a different
 * readFile Buffer would intentionally fail Gen-Cypher's source-identity guard. */
import { readFile } from "node:fs/promises";
import { createRequire } from "node:module";
const localRequire = createRequire(__filename);
const load = () => import("@ogen-technologies/gen-cypher/wasm");
let pending: ReturnType<typeof load> | undefined;
export function engine() {
  return (pending ??= (async () => {
    const module = await load();
    await module.initGenCypherWasm({
      moduleOrPath: await readFile(
        localRequire.resolve(
          "@ogen-technologies/gen-cypher/wasm/gen_cypher_wasm_bg.wasm",
        ),
      ),
    });
    return module;
  })());
}
