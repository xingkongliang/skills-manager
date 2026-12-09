import { existsSync } from 'node:fs';
import { delimiter, dirname, join } from 'node:path';
import { spawnSync } from 'node:child_process';

function canRun(command, args = ['--version']) {
  const result = spawnSync(command, args, { stdio: 'ignore' });
  return result.status === 0;
}

function resolveCargo() {
  if (process.env.CARGO && existsSync(process.env.CARGO)) {
    return process.env.CARGO;
  }

  if (canRun('cargo')) {
    return 'cargo';
  }

  const rustupCheck = spawnSync('rustup', ['which', 'rustc'], { encoding: 'utf8' });
  if (rustupCheck.status === 0) {
    const rustcPath = rustupCheck.stdout.trim();
    if (rustcPath) {
      const cargoPath = join(dirname(rustcPath), 'cargo');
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

// `cli`, `build` and `install` are the CLI, as before; `tui`, `tui:build` and
// `tui:install` do the same for sk-tui, the other binary of the crate.
const bin = mode?.startsWith('tui') ? 'sk-tui' : 'skills-manager-cli';
const baseArgs = ['--manifest-path', 'src-tauri/Cargo.toml', '--bin', bin];
const cargoArgs =
  mode === 'cli' || mode === 'tui'
    ? ['run', '--quiet', ...baseArgs, '--', ...extraArgs]
    : mode === 'build' || mode === 'tui:build'
      ? ['build', ...baseArgs]
      : mode === 'install' || mode === 'tui:install'
        ? ['install', '--path', 'src-tauri', '--bin', bin, '--locked', '--force']
        : null;

if (!cargoArgs) {
  console.error(`unknown mode: ${mode}`);
  process.exit(2);
}

const result = spawnSync(cargo, cargoArgs, {
  stdio: 'inherit',
  env: {
    ...process.env,
    PATH: `${dirname(cargo)}${delimiter}${process.env.PATH ?? ''}`,
  },
});

if (result.error) {
  console.error(result.error.message);
  process.exit(1);
}

process.exit(result.status ?? 1);
