# M0 预研结论（sk-tui）

测量时间：2026-12-07。代码基线：`main` 的 `899a897`。测量机器：Ubuntu 22.04.5（x86_64），Rust 1.100.1，Node 22.23.5，Tauri CLI 2.10.0。

本地构建 deb 时带上了 `--config '{"bundle":{"createUpdaterArtifacts":false}}'`，因为本机没有 updater 签名私钥。这只影响 `.sig` 和 updater 归档，不改变 deb 的内容；发布 workflow 仍按原配置签名。

## Q0 依赖版本

- `ratatui = "0.30.2"`，crates.io 当前最新稳定版。
- ratatui 0.30.2 的 `rust-version` 是 **1.88.0**。CI 使用 `dtolnay/rust-toolchain@stable`（本机为 1.100.1），满足要求。
- `src-tauri/Cargo.toml` 的 `rust-version = "1.77.2"` 按计划未改。它本来就不代表实际下限（仓库代码已用到 1.82 的 `is_none_or`），ratatui 的 1.88 也不在 CI 的约束内。
- 按计划只加 `ratatui`，没有加 `crossterm`；后续代码应使用 `ratatui::crossterm`。
- `Cargo.lock` 因此新增 84 个包。其中只有两项是已有包的版本变化：`bitflags` 2.11.0 → 2.13.2、`libc` 0.2.182 → 0.2.191。这是 ratatui 的依赖图强制要求的（`cargo update -p bitflags --precise 2.11.0` / `-p libc --precise 0.2.182` 都会被拒绝），不是手工升级；其余变化只是新增了并存的包。

## Q1 是否进安装包、路径在哪里

**结论：能进 deb，位置是 `/usr/bin/sk-tui`，但必须显式写 `[[bin]]`。**

只把二进制放在 `src-tauri/src/bin/sk-tui/main.rs`（Cargo 能识别，`cargo metadata` 里也有 `bin:sk-tui`）时，Tauri 2.10.0 会编译出 `target/debug/sk-tui`，但 **不会把它复制进 deb**：

```text
$ dpkg -c src-tauri/target/debug/bundle/deb/skills-manager_1.45.0_amd64.deb | grep usr/bin
usr/bin/skills-manager-cli
usr/bin/skills-manager
```

0.1 里写的退路（入口改为 `src/bin/sk-tui.rs`）也单独试过：同样被编译、同样没有进 deb。因此不是目录形式（`src/bin/sk-tui/main.rs`）独有的问题。

最终在 `src-tauri/Cargo.toml` 增加：

```toml
[[bin]]
name = "sk-tui"
path = "src/bin/sk-tui/main.rs"
```

保留了目录形式（后续模块仍可正常 `mod app;` 到 `src/bin/sk-tui/app.rs`），然后重新打包：

```text
$ dpkg -c src-tauri/target/debug/bundle/deb/skills-manager_1.45.0_amd64.deb | grep usr/bin
usr/bin/sk-tui
usr/bin/skills-manager-cli
usr/bin/skills-manager
```

已有的 `skills-manager-cli` 不需要 `[[bin]]` 也能进 deb，但这次新增的 `sk-tui` 不能；不要把它们当成同一种情况。M1 之后新增模块时不要删掉这条 `[[bin]]`。

macOS 和 Windows 没有本机安装包可查。按 Tauri 的同一套 bundler 逻辑，预期分别在 `.app/Contents/MacOS/sk-tui` 和安装目录下；这两条需要由 Q5 的 CI（或后续真机）确认，标记为**推断**。

## Q2 是否依赖 GTK / WebKit

**结论：不依赖。与 CLI 一致，可以在没有桌面环境的服务器或 WSL 里运行。**

```text
$ ldd target/release/sk-tui | grep -Ei 'webkit|gtk|soup'
（无输出）

$ ldd target/release/skills-manager-cli | grep -Ei 'webkit|gtk|soup'
（无输出）
```

`sk-tui` 的动态依赖只有 `libgcc_s.so.1`、`libc.so.6` 和 loader（共 4 行 `ldd` 输出）；CLI 是 7 行。两者都没有 GTK/WebKit/libsoup。

计划中的“干净容器里运行”这一步**没有执行**：本机没有 Docker（`docker: command not found`）。从 `ldd` 结果看，除了 glibc 没有额外运行时依赖，但严格结论仍需在 CI 或一台无桌面机器上补跑：

```bash
docker run --rm -v $PWD/src-tauri/target/release:/b debian:stable-slim /b/sk-tui --version
```

## Q3 安装包增大了多少

在同一台机器、同一份前端产物、相同 `--bundles deb` 配置下，添加 sk-tui 前后各构建一次 release deb：

| 项目 | 大小（字节） | 说明 |
|---|---:|---|
| 添加前 deb | 25,631,342 | `skills-manager` + `skills-manager-cli` |
| 添加后 deb | 26,037,252 | 多一个 `usr/bin/sk-tui` |
| 增量 | **+405,910**（约 396 KiB，+1.58%） | deb 是压缩后的体积 |
| `target/release/sk-tui` | 1,026,640 | 当前骨架只链接了 clap |
| `target/release/skills-manager-cli` | 26,038,744 | 对照 |
| `target/release/skills-manager` | 51,748,000 | 对照 |

注意：这个增量只代表 M0 的骨架。M2 之后 sk-tui 会开始调用 `app_lib`，静态链接的体积会明显上升，预计接近 CLI（约 25 MB，压缩后约 7–10 MB 量级）。真正的包体积影响应在 M9 发版前按最终二进制重测一次。

## Q4 与桌面端同时运行是否安全

**结论：安全，沿用 CLI 的同一机制。**

M2 之后 sk-tui 会调用 `app_state::initialize_cli_store()`（`src-tauri/src/core/app_state.rs:58`），与 `skills-manager-cli` 完全一致：共用同一个 SQLite 数据库和 repo lock；桌面端的文件 watcher 会在 CLI/TUI 改动 metadata 或部署后刷新界面。README 的 “Concurrent use with the desktop app” 一节描述的就是这套行为，不需要新增锁，也不要在 TUI 里直接打开数据库。

## Q5 Windows 和 macOS 能否构建

**本机只验证了 Linux。macOS / Windows 需要 PR 上的 CI 结果。M0 的 PR（#3）已推送到 `feat/sk-tui` 并合并，这一项以 PR 上三个平台的 CI 结果为准；按维护者决定，M0 验收中的“三个平台的 CI 全部通过”暂不勾选，不影响进入 M1。**

已经能确认的是：sk-tui 使用 clap + anyhow + 可选的 ratatui，没有 `cfg(windows)` 代码，也没有加 `windows_subsystem` 属性；`test.yml` 的 `cargo test --manifest-path src-tauri/Cargo.toml` 会在 macOS、Windows、Linux 三个 job 里编译包内所有二进制。三个平台的 CI 结果以该 PR 的 GitHub Actions 为准。

## 本地验收记录

- `cargo run --manifest-path src-tauri/Cargo.toml --bin sk-tui -- --version` → `sk-tui 1.45.0`。
- `cargo test --manifest-path src-tauri/Cargo.toml --bin sk-tui` → 0 passed / 0 failed（当前还没有单元测试）。
- `cargo test --manifest-path src-tauri/Cargo.toml` → 718 个测试中 709 通过、7 忽略、**2 失败**。
  - 两个失败在 `main` 上同样复现，与本次改动无关，是本机环境导致：
    1. `core::cli_bridge::tests::a_bridge_that_cannot_be_invalidated_blocks_the_publish`：测试用 `chmod 0500` 让目录不可写，但本机以 root 运行，权限位不生效，随后 `set_permissions` 找不到已被删除的目录。
    2. `core::git_fetcher::tests::a_detached_checkout_fails_on_a_missing_object_without_reaching_the_remote`：本机 git 2.34 的 partial clone 行为不满足测试的前置条件（`setup must produce a genuine partial clone`）。
  - 去掉本机 `/etc/gitconfig` 的 `commit.gpgsign=true`（用 `GIT_CONFIG_NOSYSTEM=1`）后，原来的 78 个 gpgsign 失败全部消失。
- `npm run tauri dev` 仍然启动桌面端：日志中的 DevCommand 是 `cargo run --no-default-features`，随后是 `Running target/debug/skills-manager`；无显示器时在 GTK 初始化处退出。`cargo run`（不带 `--bin`）同样进入 `skills_manager::main`，说明 `default-run = "skills-manager"` 未被改变。
- `cargo clippy --bin sk-tui -- -D warnings` 在 Rust 1.100.1 上被仓库原有的 lib lint 拦住（32 个 `needless_borrow` / `useless_vec` 等），sk-tui 自身没有产生 warning。这是既有代码与新 stable 的 lint 差异，不在 M0 修。
- `rustfmt --check src-tauri/src/bin/sk-tui/main.rs` 通过。仓库整体的 `cargo fmt --check` 会报 `skills-manager-cli.rs` 的既有格式差异。

## 对 M1 的提示

`src-tauri/Cargo.toml` 里的 `[[bin]]` 是 M0 的额外改动；M9 发布时 `prepare-release.mjs` 仍只改 `[package] version`，不需要为它做特殊处理。CI 的 `cargo test` 会自动编译这条 bin 的测试。

## 验收状态（M0–M2 review，2026-12-09）

- 「三个平台的 CI 全部通过」在 M0/M1/M2 都无法勾选：GitHub fork `lekai63/skills-manager` 上从来没有 Actions 运行记录（PR 也都在 CNB 上），目前唯一存在的 CI 是 CNB 的 Linux 测试（push 触发）。M0（b097311）、M1（a2829b7）、M2（bcf0a36）三个提交的 Linux 流水线全部绿，测试数分别为 743、743、777（M2 新增 sk-tui 的 34 个测试；lib 718 与 CLI 25 始终不变）。
- M1 黄金对比、clippy 归属检查与 M2 的四个手动检查由 review 用的临时分支 `tui/m0-m2-verify` 在云端复跑（build `cnb-ou4-1k9cbe43a`），结果见 M1/M2 文档的验收记录；远端分支已删，验证脚本留在本地同名分支上。
