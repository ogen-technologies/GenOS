import { spawn, type ChildProcess } from "node:child_process";
import path from "node:path";
import type { ProjectMetadata } from "../../core/catalog/package";

/** The installed Rust tool is the same canonical decoder as the OS. No shell,
 * file paths from a publisher, unbounded queue or permissive fallback. */
export class ManifestValidator {
  private readonly children = new Set<ChildProcess>();
  private closed = false;
  constructor(
    private readonly executable = process.env.OGEN_CONTRACT_VALIDATOR ??
      (process.env.NODE_ENV === "production"
        ? ""
        : path.resolve(process.cwd(), "../../target/debug/gen-app-tool")),
  ) {}
  async validate(bytes: Uint8Array): Promise<void> {
    if (bytes.length === 0 || bytes.length > 4096)
      throw new Error("package_invalid");
    await this.run("validate-manifest", bytes, "ogen-manifest-valid:6\n");
  }
  async validatePackage(
    bytes: Uint8Array,
  ): Promise<ProjectMetadata | undefined> {
    if (bytes.length < 16 || bytes.length > 2 * 1024 * 1024)
      throw new Error("package_invalid");
    const prefix = "ogen-package-valid:6\n";
    const output = await this.run("validate-package", bytes, prefix, true);
    let value: unknown;
    try {
      value = JSON.parse(output.slice(prefix.length));
    } catch {
      throw new Error("package_invalid");
    }
    if (value === null) return undefined;
    if (!value || typeof value !== "object" || Array.isArray(value))
      throw new Error("package_invalid");
    const item = value as Record<string, unknown>;
    const fields = [
      "schema",
      "project",
      "revision",
      "sourceDigest",
      "programDigest",
    ];
    if (
      Object.keys(item).length !== fields.length ||
      fields.some((key) => !(key in item)) ||
      item.schema !== "ogen-project-metadata:1" ||
      typeof item.revision !== "string" ||
      !/^[1-9][0-9]{0,19}$/.test(item.revision) ||
      BigInt(item.revision) > 0xffffffffffffffffn ||
      [item.project, item.sourceDigest, item.programDigest].some(
        (value) =>
          typeof value !== "string" ||
          !/^[a-f0-9]{64}$/.test(value) ||
          /^0+$/.test(value),
      )
    )
      throw new Error("package_invalid");
    return {
      schema: "ogen-project-metadata:1",
      project: item.project as string,
      revision: item.revision,
      sourceDigest: item.sourceDigest as string,
      programDigest: item.programDigest as string,
    };
  }
  async health(): Promise<void> {
    await this.run("contract-version", new Uint8Array(), "ogen-contract:6\n");
  }
  private async run(
    command: string,
    bytes: Uint8Array,
    expected: string,
    json = false,
  ): Promise<string> {
    if (this.closed || !path.isAbsolute(this.executable))
      throw new Error("manifest_validator_unavailable");
    if (this.children.size >= 2) throw new Error("manifest_validator_busy");
    return new Promise<string>((resolve, reject) => {
      const child = spawn(this.executable, [command], {
        shell: false,
        stdio: ["pipe", "pipe", "pipe"],
      });
      this.children.add(child);
      let output = "",
        total = 0,
        settled = false;
      const finish = (error?: string) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        if (error) reject(new Error(error));
        else resolve(output);
      };
      const timer = setTimeout(() => {
        child.kill("SIGKILL");
        finish("manifest_validator_timeout");
      }, 2000);
      const accept = (data: Buffer, stdout: boolean) => {
        total += data.length;
        if (total > 2048) {
          child.kill("SIGKILL");
          finish("manifest_validator_output");
          return;
        }
        if (stdout) output += data.toString("utf8");
      };
      child.stdout!.on("data", (b: Buffer) => accept(b, true));
      child.stderr!.on("data", (b: Buffer) => accept(b, false));
      child.once("error", () => {
        this.children.delete(child);
        finish("manifest_validator_unavailable");
      });
      child.once("close", (code, signal) => {
        this.children.delete(child);
        finish(
          this.closed || signal
            ? "manifest_validator_unavailable"
            : code === 0 &&
                (json ? output.startsWith(expected) : output === expected)
              ? undefined
              : "package_invalid",
        );
      });
      child.stdin!.on("error", () => {
        child.kill("SIGKILL");
        finish("manifest_validator_unavailable");
      });
      // contract-version has no input and may exit before Node writes even an
      // empty chunk. Close stdin without a write; real payload failures still
      // reject through the same error handler and exact exit/output checks.
      if (bytes.byteLength === 0) child.stdin!.end();
      else child.stdin!.end(bytes);
    });
  }
  close(): void {
    this.closed = true;
    for (const child of this.children) child.kill("SIGKILL");
  }
}
