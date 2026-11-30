import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';
import { resolveRustToolchainEnv } from './rust-toolchain.mjs';

let env;
try {
  env = resolveRustToolchainEnv(process.env);
} catch (error) {
  console.error(error instanceof Error ? error.message : String(error));
  process.exit(1);
}

const tauriArgs = process.argv.slice(2);
const localTauriJs = join(process.cwd(), 'node_modules', '@tauri-apps', 'cli', 'tauri.js');
const localTauriBin = join(
  process.cwd(),
  'node_modules',
  '.bin',
  process.platform === 'win32' ? 'tauri.cmd' : 'tauri',
);

let result;
if (existsSync(localTauriJs)) {
  result = spawnSync(process.execPath, [localTauriJs, ...tauriArgs], {
    stdio: 'inherit',
    env,
  });
} else if (existsSync(localTauriBin)) {
  result = spawnSync(localTauriBin, tauriArgs, {
    stdio: 'inherit',
    env,
    shell: process.platform === 'win32',
  });
} else {
  console.error('Tauri CLI not found in node_modules. Run `npm install` first.');
  process.exit(127);
}

if (result.error) {
  console.error(result.error.message);
  process.exit(1);
}

process.exit(result.status ?? 1);
