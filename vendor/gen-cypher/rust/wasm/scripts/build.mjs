#!/usr/bin/env node
import { mkdir, mkdtemp, readFile, readdir, rename, rm, copyFile, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { run, config, environment, directory, root, requireTools } from './toolchain.mjs';
import { sourceRecords, digest, output, verifyMemory } from './artifacts.mjs';

await requireTools();
const sources = await sourceRecords();
const pkg = JSON.parse(await readFile(path.join(root, 'package.json'), 'utf8'));
for (const name of ['rust/Cargo.toml', 'rust/wasm/Cargo.toml']) {
  const version = (await readFile(path.join(root, name), 'utf8')).match(/^version\s*=\s*"([^"]+)"/m)?.[1];
  if (version !== pkg.version) throw new Error(`Package version mismatch: ${name}`);
}
const targetDirectory = path.join(root, 'rust/target');
const buildEnvironment = { ...environment,
  CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS: '-C link-arg=--max-memory=268435456',
};
delete buildEnvironment.RUSTFLAGS;
delete buildEnvironment.CARGO_ENCODED_RUSTFLAGS;
// Target-scoped flags do not affect native or Android builds. No threads,
// imported/shared memory or WASI are required. Trap on linear-memory exhaustion.
await run('cargo', [`+${config.rust}`, 'build', '--locked', '--manifest-path', 'rust/Cargo.toml',
  '-p', 'gen-cypher-wasm-v3', '--target', config.target, '--profile', config.profile,
  '--target-dir', targetDirectory], { env: buildEnvironment });
await mkdir(path.dirname(output), { recursive: true });
const staging = await mkdtemp(path.join(path.dirname(output), '.wasm-build-'));
try {
  await run('wasm-bindgen', [path.join(targetDirectory, config.target, config.profile, 'gen_cypher_wasm.wasm'),
    '--target', 'web', '--out-dir', staging, '--out-name', 'gen_cypher_wasm', '--typescript']);
  for (const file of ['index.js', 'index.d.ts']) await copyFile(path.join(directory, 'web', file), path.join(staging, file));
  const binary = await readFile(path.join(staging, 'gen_cypher_wasm_bg.wasm'));
  const module = await WebAssembly.compile(binary);
  const imports = WebAssembly.Module.imports(module);
  if (imports.some(item => /wasi/i.test(item.module) || item.kind === 'memory')) {
    throw new Error('Unexpected WASI or imported-memory dependency');
  }
  verifyMemory(binary, 268435456);
  if (JSON.stringify(sources) !== JSON.stringify(await sourceRecords())) {
    throw new Error('Sources changed during the WASM build; rebuild from a stable working tree.');
  }
  const manifest = { schema: 1, packageVersion: pkg.version, abi: 3, suiteId: 0x0305,
    toolchain: config, linearMemoryMaximumBytes: 268435456,
    sources, artifacts: [] };
  for (const file of (await readdir(staging)).sort()) {
    const data = await readFile(path.join(staging, file));
    manifest.artifacts.push({ file, bytes: data.length, sha256: digest(data) });
  }
  await writeFile(path.join(staging, 'manifest.json'), JSON.stringify(manifest, null, 2) + '\n');
  // Replace only this generated subdirectory after the entire build succeeds.
  await rm(output, { recursive: true, force: true });
  await rename(staging, output);
  console.log(`WASM V3: ${binary.length.toLocaleString('en-US')} bytes; ESM and TypeScript in bin/wasm/`);
} finally { await rm(staging, { recursive: true, force: true }); }
