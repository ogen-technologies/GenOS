import { spawn } from 'node:child_process';
import { accessSync, constants, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const directory = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
export const root = path.resolve(directory, '../..');
export const config = JSON.parse(readFileSync(path.join(directory, 'toolchain.json'), 'utf8'));
export const toolsDirectory = path.join(root, '.build-tools/wasm');
export const environment = { ...process.env };
const extension = process.platform === 'win32' ? '.exe' : '';
// Setup and every build use the same persistent installation, independently
// of a terminal's PATH. Explicit Cargo/Rustup homes remain supported for CI.
environment.CARGO_HOME ||= path.join(toolsDirectory, 'cargo');
environment.RUSTUP_HOME ||= path.join(toolsDirectory, 'rustup');
environment.PATH = [path.join(environment.CARGO_HOME, 'bin'),
  environment.PATH ?? ''].join(path.delimiter);

export function toolPath(command) { return path.join(environment.CARGO_HOME, 'bin', command + extension); }
export function hasTool(command) {
  try { accessSync(toolPath(command), constants.X_OK); return true; } catch { return false; }
}

export function run(command, args, { capture = false, env = environment, cwd = root } = {}) {
  return new Promise((resolve, reject) => {
    const executable = ['cargo', 'rustup', 'wasm-bindgen'].includes(command) ? toolPath(command) : command;
    const child = spawn(executable, args, { env, cwd, stdio: capture ? ['ignore', 'pipe', 'inherit'] : 'inherit' });
    let output = '';
    if (capture) child.stdout.on('data', data => { output += data; });
    child.once('error', error => reject(new Error(`${command}: ${error.message}. Run npm run setup:wasm.`, { cause: error })));
    child.once('close', (code, signal) => code === 0 ? resolve(output.trim())
      : reject(new Error(`${command} failed (${signal ?? `exit ${code}`}). See the output above.`)));
  });
}

export async function requireTools() {
  const missing = ['rustup', 'cargo', 'wasm-bindgen'].filter(command => !hasTool(command));
  if (missing.length) {
    throw new Error(`Missing Rust/WASM tools: ${missing.join(', ')}. Run npm run setup:wasm. Expected executables in ${path.join(environment.CARGO_HOME, 'bin')}.`);
  }
  const version = await run('wasm-bindgen', ['--version'], { capture: true });
  if (version !== `wasm-bindgen ${config.wasmBindgen}`) {
    throw new Error(`Expected wasm-bindgen ${config.wasmBindgen}; got ${version}. Run npm run setup:wasm.`);
  }
  const targets = await run('rustup', ['target', 'list', '--installed', '--toolchain', config.rust], { capture: true });
  if (!targets.split(/\s+/).includes(config.target)) throw new Error('Missing WASM target. Run npm run setup:wasm.');
}
