# M0 预研与二进制骨架

**PR**：PR-A（单独提交）　**前置**：无　**REVIEW 深度**：Deep（改依赖 manifest，影响桌面安装包内容）

## 目标

1. 按决策 D4，把 `sk-tui` 做成 `skills-manager` 包的第二个附带二进制：与 `skills-manager-cli` 一样放在 `src-tauri/src/bin/`，并随桌面安装包一起发布。
2. 实测 5 个会影响后续工作的问题，结论写入 `docs/sk-tui/M0-findings.md`。

## 背景：放在 `src/bin/` 意味着什么

- `src-tauri/src/core/cli_bridge.rs` 文件头的注释写明：Tauri 会把这个 crate 的每个二进制都打进安装包，`skills-manager-cli` 就是这样进去的。`sk-tui` 放在同一目录后，会以同样的方式进入安装包：
  - `.deb` / `.rpm`：位于 `/usr/bin`，在 PATH 上。
  - macOS：在 `.app/Contents/MacOS/` 里。
  - Windows：在安装目录里。
  - 后两种情况都**不在** PATH 上。
- 与 CLI 共用一个包，下面这些都自动成立，**不需要额外处理**：
  - 版本号用 `env!("CARGO_PKG_VERSION")`，`prepare-release.mjs` 已经会更新它。
  - Windows 的 long-path manifest：`src-tauri/build.rs` 中的 tauri-build 会对本包的所有二进制生效，#298。
  - `Cargo.lock` 和 `target/` 的位置不变。
  - `cargo test --manifest-path src-tauri/Cargo.toml` 会自动运行 sk-tui 中的单元测试。
- 代价：
  - ratatui 成为整个包的依赖，桌面端的编译时间会增加；但桌面端本身没有用到它，链接时会被去掉。
  - sk-tui 和 CLI 一样，会静态链接整个 `app_lib`，所以安装包会再增加一个与 CLI 体积相近的二进制。Q3 会实测增加了多少。

## 任务

### 0.1 目录形式的多文件二进制

后续的模块很多，所以采用 Cargo 的目录形式：`src-tauri/src/bin/sk-tui/main.rs`。Cargo 会自动把它识别为名为 `sk-tui` 的二进制，**不需要**在 `Cargo.toml` 中写 `[[bin]]`。

```text
src-tauri/src/bin/
├── skills-manager-cli.rs        （已有）
└── sk-tui/
    └── main.rs                   （本阶段只有这一个文件，后续模块都放在这个目录中）
```

如果 Q1 发现 Tauri 打包时不能识别目录形式的二进制，就改用退路方案：入口改为 `src/bin/sk-tui.rs`，再用 `#[path = "sk-tui/app.rs"] mod app;` 这样的写法引用同目录下的模块文件。在 findings 中记录最后采用了哪种方案。

### 0.2 依赖（`src-tauri/Cargo.toml` 的 `[dependencies]`）

只加一个：

```toml
# Terminal UI for the sk-tui binary (src/bin/sk-tui). Use its re-exported
# crossterm (`ratatui::crossterm`) rather than a separate crossterm version.
ratatui = "<M0 时最新的稳定版>"
```

- `clap`、`anyhow`、`serde_json`、`dunce`、`dirs`、`tempfile`（dev 依赖）都已经在包里，不需要再加。
- **不要**使用 `optional = true` 加 `required-features`。Tauri 打包时会默认 `src/bin/` 下的每个二进制都已经构建好；用 feature 关掉 sk-tui 后，打包可能会失败，或者漏掉它。
- 选择 crates.io 上当前最新的稳定版 ratatui，并确认它的 MSRV 不高于 CI 使用的 stable 工具链（`dtolnay/rust-toolchain@stable`）。
- `Cargo.toml` 中声明的 `rust-version = "1.77.2"` **不要改**。它本来就低于代码实际的要求：代码里用了 `is_none_or`，需要 1.82。这个问题与 sk-tui 无关。选定的 ratatui 版本和它的 MSRV 都写进 findings。

### 0.3 最小 `src-tauri/src/bin/sk-tui/main.rs`

```rust
//! sk-tui: set up skills for the current workspace (or, from the home
//! directory, for every agent) in a terminal UI. Ships next to
//! `skills-manager-cli` and calls the same `app_lib` code.

use clap::Parser;

#[derive(Parser, Debug)]
#[command(name = "sk-tui", version, about = "Set up skills for this workspace")]
struct Args {}

fn main() -> anyhow::Result<()> {
    let _args = Args::parse();
    eprintln!("sk-tui {}: not implemented yet", env!("CARGO_PKG_VERSION"));
    Ok(())
}
```

- **不要**加 `windows_subsystem` 属性。sk-tui 和 CLI 一样是控制台程序。`src/main.rs` 中的 `windows_subsystem = "windows"` 只作用于桌面端主程序。
- 这一阶段**不要**打开 store，也不要初始化终端。

### 0.4 CI

不需要改。`.github/workflows/test.yml` 中的 `cargo test --manifest-path src-tauri/Cargo.toml` 已经覆盖了包内所有二进制的测试。

### 0.5 实测五个问题，写入 `docs/sk-tui/M0-findings.md`

| # | 问题 | 怎么验证 | 通过标准 |
|---|---|---|---|
| Q1 | sk-tui 是否被打进安装包，路径在哪里？ | Linux：`npm ci && npm run tauri build -- --debug --bundles deb,appimage`，然后运行 `dpkg -c src-tauri/target/debug/bundle/deb/*.deb \| grep -E 'sk-tui\|skills-manager-cli'`。如有 macOS，再看 `.app/Contents/MacOS/` 下的文件 | deb 中**同时有** `usr/bin/skills-manager-cli` 和 `usr/bin/sk-tui`。如果没有 sk-tui，改用 0.1 中的退路方案后重新验证 |
| Q2 | sk-tui 运行时是否依赖 GTK/WebKit？这会影响它在没有桌面环境的服务器或 WSL 上能否使用 | `cargo build --release --manifest-path src-tauri/Cargo.toml --bin sk-tui --bin skills-manager-cli`，对两个二进制分别运行 `ldd … \| grep -Ei 'webkit\|gtk\|soup'`。再到干净容器中运行：`docker run --rm -v $PWD/src-tauri/target/release:/b debian:stable-slim /b/sk-tui --version` | sk-tui 的结果与 CLI 一致。如果 CLI 能在干净容器中运行而 sk-tui 不能，**停下来报告**，不要在 M0 中修 |
| Q3 | 安装包会大多少？ | 在添加 sk-tui 之前和之后，各构建一次 release 版的 deb，比较 `.deb` 的大小和 `target/release/sk-tui` 的大小 | 把具体数字写进 findings，交给维护者评估 |
| Q4 | 与桌面端同时运行是否安全？ | README 的 “Concurrent use with the desktop app” 一节已经说明：两者共用 SQLite 和 repo lock，桌面端的 watcher 会刷新界面。只需写明 sk-tui 沿用同一机制，即调用 `app_state::initialize_cli_store()` | 写明结论 |
| Q5 | Windows 和 macOS 能否构建？ | 本 PR 在 macOS 和 Windows 上的 CI 通过 | CI 通过 |

## 涉及的文件

- `src-tauri/Cargo.toml`：只加 `ratatui`。
- `src-tauri/Cargo.lock`：新增依赖带来的变化。
- `src-tauri/src/bin/sk-tui/main.rs`：新增。
- `docs/sk-tui/M0-findings.md`：新增。`docs/` 在 `.gitignore` 中，提交时要用 `git add -f`。

## 验收标准

- [x] `cargo test --manifest-path src-tauri/Cargo.toml` 全部通过，原有测试数量不变。
- [x] `cargo run --manifest-path src-tauri/Cargo.toml --bin sk-tui -- --version` 输出 `sk-tui 1.45.0`，即 app 当前的版本。
- [x] `npm run tauri dev` 仍然启动桌面端，而不是 sk-tui。`default-run = "skills-manager"` 已经保证了这一点，这里只需实测确认。
- [x] Q1–Q5 的结论都写进 findings，Q1 中明确写出 sk-tui 在安装包中的路径。
- [ ] 三个平台的 CI 全部通过。

## 不做

- 不改 `release.yml`，M9 再改。
- 不改 `cli_bridge.rs`。把 sk-tui 复制到 `~/.skills-manager/bin/` 的工作在 M8 中做。
- 不实现任何 TUI 功能。
