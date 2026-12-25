import { createHash } from 'node:crypto';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { config, environment, hasTool, run } from './toolchain.mjs';

// Official archived installers and their SHA-256 values are pinned together.
// No shell profile is edited; installed tools live in CARGO_HOME/RUSTUP_HOME.
export async function installRustup() {
  if (hasTool('rustup') && hasTool('cargo')) return;
  const arch = { x64: 'x86_64', arm64: 'aarch64' }[process.arch];
  const system = { linux: 'unknown-linux-gnu', darwin: 'apple-darwin', win32: 'pc-windows-msvc' }[process.platform];
  const host = `${arch}-${system}`;
  if (!config.rustup.installers[host]
      || (process.platform === 'linux' && !process.report.getReport().header.glibcVersionRuntime)) {
    throw new Error('Automatic Rustup setup supports GNU Linux, macOS and Windows on x64/arm64. On this host, install Rustup manually and set CARGO_HOME and RUSTUP_HOME.');
  }
  const filename = `rustup-init${process.platform === 'win32' ? '.exe' : ''}`;
  const url = `https://static.rust-lang.org/rustup/archive/${config.rustup.version}/${host}/${filename}`;
  console.error(`Installing Rustup ${config.rustup.version} for ${host} in ${environment.CARGO_HOME}`);
  const response = await fetch(url, { redirect: 'error', signal: AbortSignal.timeout(60000) });
  if (!response.ok) throw new Error(`Rustup download failed: HTTP ${response.status} (${url})`);
  const installer = Buffer.from(await response.arrayBuffer());
  if (createHash('sha256').update(installer).digest('hex') !== config.rustup.installers[host]) {
    throw new Error('Rustup installer SHA-256 mismatch; refusing to execute it.');
  }
  const temporary = await mkdtemp(path.join(tmpdir(), 'gen-cypher-rustup-installer-'));
  try {
    const executable = path.join(temporary, filename);
    await writeFile(executable, installer, { mode: 0o700 });
    await run(executable, ['-y', '--no-modify-path', '--default-toolchain', 'none', '--profile', 'minimal']);
  } finally { await rm(temporary, { recursive: true, force: true }); }
}
