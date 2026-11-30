import { existsSync } from 'node:fs';
import { delimiter, dirname, join } from 'node:path';
import { spawnSync } from 'node:child_process';
import { resolveRustToolchainEnv } from './rust-toolchain.mjs';

let env;
try {
  env = resolveRustToolchainEnv(process.env);
} catch (error) {
  console.error(error instanceof Error ? error.message : String(error));
  process.exit(1);
}

function canRun(command, args = ['--version']) {
  const result = spawnSync(command, args, { stdio: 'ignore', env });
  return result.status === 0;
}

function resolveCargo() {
  if (env.CARGO && existsSync(env.CARGO)) {
    return env.CARGO;
  }

  if (canRun('cargo')) {
    return 'cargo';
  }

  const rustupCheck = spawnSync('rustup', ['which', 'rustc'], { encoding: 'utf8', env });
  if (rustupCheck.status === 0) {
    const rustcPath = rustupCheck.stdout.trim();
    if (rustcPath) {
      const cargoName = process.platform === 'win32' ? 'cargo.exe' : 'cargo';
      const cargoPath = join(dirname(rustcPath), cargoName);
      if (existsSync(cargoPath)) {
        return cargoPath;
      }
    }
  }

  console.error('cargo not found. Install Rust or ensure cargo/rustup is on PATH.');
  process.exit(127);
}

const mode = process.argv[2];
const extraArgs = process.argv.slice(3);
const cargo = resolveCargo();

const baseArgs = ['--manifest-path', 'src-tauri/Cargo.toml', '--bin', 'skills-manager-cli'];
const cargoArgs =
  mode === 'cli'
    ? ['run', '--quiet', ...baseArgs, '--', ...extraArgs]
    : mode === 'build'
      ? ['build', ...baseArgs]
      : mode === 'install'
        ? ['install', '--path', 'src-tauri', '--bin', 'skills-manager-cli', '--locked', '--force']
        : mode === 'test'
          ? ['test', '--manifest-path', 'src-tauri/Cargo.toml', ...extraArgs]
          : null;

if (!cargoArgs) {
  console.error(`unknown mode: ${mode}`);
  process.exit(2);
}

const result = spawnSync(cargo, cargoArgs, {
  stdio: 'inherit',
  env: {
    ...env,
    PATH: `${dirname(cargo)}${delimiter}${env.PATH ?? ''}`,
  },
});

if (result.error) {
  console.error(result.error.message);
  process.exit(1);
}

process.exit(result.status ?? 1);
