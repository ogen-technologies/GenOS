import { createHash } from 'node:crypto';
import { readFile, readdir } from 'node:fs/promises';
import path from 'node:path';
import { root, directory } from './toolchain.mjs';

export const output = path.join(root, 'bin/wasm');
export const digest = data => createHash('sha256').update(data).digest('hex');

// Check the emitted binary, not just the linker command: exactly one private
// wasm32 memory, with a finite maximum. WebAssembly.compile validates the rest.
export function verifyMemory(binary, maximumBytes) {
  let offset = 8;
  function uleb() {
    let value = 0, scale = 1;
    for (let i = 0; i < 5 && offset < binary.length; i++) {
      const byte = binary[offset++];
      value += (byte & 127) * scale;
      if (!(byte & 128)) return value;
      scale *= 128;
    }
    throw new Error('Invalid WASM integer');
  }
  let found = false;
  while (offset < binary.length) {
    const id = binary[offset++];
    const size = uleb(), end = offset + size;
    if (end > binary.length) throw new Error('Invalid WASM section');
    if (id === 5) {
      if (found || uleb() !== 1 || uleb() !== 1) throw new Error('Expected one private, bounded wasm32 memory');
      const minimum = uleb(), maximum = uleb();
      if (minimum > maximum || maximum * 65536 !== maximumBytes || offset !== end) {
        throw new Error('Unexpected WASM memory bounds');
      }
      found = true;
    }
    offset = end;
  }
  if (!found) throw new Error('Missing private WASM memory');
}
async function files(dir) {
  const output = [];
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const name = path.join(dir, entry.name);
    if (entry.isDirectory()) output.push(...await files(name));
    else output.push(name);
  }
  return output;
}
export async function sourceRecords() {
  const sources = [path.join(root, 'package.json'), path.join(root, 'rust/Cargo.toml'),
    path.join(root, 'rust/Cargo.lock'), path.join(directory, 'Cargo.toml'), path.join(directory, 'toolchain.json'),
    ...await files(path.join(root, 'rust/src')), ...await files(path.join(directory, 'src')),
    ...await files(path.join(directory, 'web')), ...await files(path.join(directory, 'scripts'))];
  return Promise.all(sources.sort().map(async name => ({
    path: path.relative(root, name).split(path.sep).join('/'), sha256: digest(await readFile(name)),
  })));
}
export async function validateArtifacts() {
  const manifest = JSON.parse(await readFile(path.join(output, 'manifest.json'), 'utf8'));
  const pkg = JSON.parse(await readFile(path.join(root, 'package.json'), 'utf8'));
  if (manifest.packageVersion !== pkg.version || manifest.abi !== 3 || manifest.suiteId !== 0x0305) {
    throw new Error('WASM version mismatch. Run npm run build:wasm.');
  }
  if (JSON.stringify(manifest.sources) !== JSON.stringify(await sourceRecords())) {
    throw new Error('WASM sources changed. Run npm run build:wasm before packaging.');
  }
  for (const item of manifest.artifacts) {
    if (path.basename(item.file) !== item.file || digest(await readFile(path.join(output, item.file))) !== item.sha256) {
      throw new Error(`WASM artifact mismatch: ${item.file}`);
    }
  }
  const names = new Set(manifest.artifacts.map(item => item.file));
  for (const name of ['index.js', 'index.d.ts', 'gen_cypher_wasm.js', 'gen_cypher_wasm_bg.wasm']) {
    if (!names.has(name)) throw new Error(`Missing WASM artifact: ${name}`);
  }
  return manifest;
}
