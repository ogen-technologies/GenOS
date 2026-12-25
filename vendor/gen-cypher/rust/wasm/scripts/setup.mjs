#!/usr/bin/env node
import { run, config, environment, requireTools } from './toolchain.mjs';
import { installRustup } from './install-rustup.mjs';

let ready = false;
try { await requireTools(); ready = true; } catch { /* Install or repair the pinned tools below. */ }
if (!ready) {
  await installRustup();
  await run('rustup', ['toolchain', 'install', config.rust, '--profile', 'minimal', '--target', config.target, '--no-self-update']);
  await run('cargo', [`+${config.rust}`, 'install', 'wasm-bindgen-cli', '--version', config.wasmBindgen,
    '--locked', '--root', environment.CARGO_HOME]);
  await requireTools();
}
console.error(`Rust/WASM tools ready in ${environment.CARGO_HOME}. You can run npm run build:package or npm run publish-private.`);
