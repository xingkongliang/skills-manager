import { spawnSync } from 'node:child_process';

/**
 * Return the preferred Rust host target triple for the given OS and CPU arch.
 */
export function preferredHostTriple(platform = process.platform, arch = process.arch) {
  switch (platform) {
    case 'win32':
      return arch === 'arm64' ? 'aarch64-pc-windows-msvc' : 'x86_64-pc-windows-msvc';
    case 'darwin':
      return arch === 'arm64' ? 'aarch64-apple-darwin' : 'x86_64-apple-darwin';
    case 'linux':
      return arch === 'arm64' ? 'aarch64-unknown-linux-gnu' : 'x86_64-unknown-linux-gnu';
    default:
      return null;
  }
}

function requiredAbiSuffix(platform) {
  switch (platform) {
    case 'win32':
      return '-pc-windows-msvc';
    case 'darwin':
      return '-apple-darwin';
    case 'linux':
      return '-unknown-linux-';
    default:
      return null;
  }
}

function defaultListToolchains() {
  const result = spawnSync('rustup', ['toolchain', 'list'], { encoding: 'utf8' });
  if (result.status !== 0 || !result.stdout) {
    return null;
  }
  return result.stdout;
}

/**
 * Parse `rustup toolchain list` output into `{ name, active }[]`.
 */
export function parseToolchainList(stdout) {
  return stdout
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean)
    .map((line) => {
      const spaceIdx = line.indexOf(' ');
      const name = spaceIdx === -1 ? line : line.slice(0, spaceIdx);
      const rest = spaceIdx === -1 ? '' : line.slice(spaceIdx + 1);
      const active = /\b(active|default|override)\b/.test(rest);
      return { name, active };
    });
}

/**
 * Return an environment object with `RUSTUP_TOOLCHAIN` set to a compatible
 * host toolchain for the current operating system when needed (for example,
 * selecting an installed MSVC toolchain on Windows when the user's default
 * rustup toolchain is GNU, which cannot compile Tauri's Windows resources).
 *
 * Respects any explicitly provided `RUSTUP_TOOLCHAIN`.
 */
export function resolveRustToolchainEnv(
  baseEnv = process.env,
  {
    platform = process.platform,
    arch = process.arch,
    listToolchains = defaultListToolchains,
  } = {},
) {
  if (baseEnv.RUSTUP_TOOLCHAIN && baseEnv.RUSTUP_TOOLCHAIN.trim()) {
    return { ...baseEnv };
  }

  const triple = preferredHostTriple(platform, arch);
  const abiSuffix = requiredAbiSuffix(platform);
  if (!triple || !abiSuffix) {
    return { ...baseEnv };
  }

  const rawList = listToolchains();
  if (!rawList) {
    return { ...baseEnv };
  }

  const toolchains = parseToolchainList(rawList);
  if (toolchains.length === 0) {
    return { ...baseEnv };
  }

  const active = toolchains.find((tc) => tc.active);
  if (active && active.name.includes(abiSuffix)) {
    return { ...baseEnv };
  }

  const exactStable = `stable-${triple}`;
  const chosen =
    toolchains.find((tc) => tc.name === exactStable) ??
    toolchains.find((tc) => tc.name.endsWith(`-${triple}`)) ??
    toolchains.find((tc) => tc.name.includes(abiSuffix));

  if (chosen) {
    return {
      ...baseEnv,
      RUSTUP_TOOLCHAIN: chosen.name,
    };
  }

  if (platform === 'win32') {
    const activeLabel = active ? ` (active toolchain: ${active.name})` : '';
    throw new Error(
      `Windows builds require an MSVC Rust toolchain${activeLabel}. ` +
        `Install one with: rustup toolchain install ${exactStable}`,
    );
  }

  return { ...baseEnv };
}
