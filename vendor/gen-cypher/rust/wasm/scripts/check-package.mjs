#!/usr/bin/env node
import { access, readFile } from 'node:fs/promises';
import path from 'node:path';
import { root } from './toolchain.mjs';
import { validateArtifacts } from './artifacts.mjs';

await validateArtifacts();
const pkg = JSON.parse(await readFile(path.join(root, 'package.json'), 'utf8'));
async function check(value) {
  if (typeof value === 'string') await access(path.join(root, value));
  else await Promise.all(Object.values(value).map(check));
}
await check(pkg.exports);
// Keep stdout available for `npm pack --json` and other release automation.
console.error('Package exports and WASM source/artifact hashes verified.');
