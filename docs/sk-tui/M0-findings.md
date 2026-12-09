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

## M9 更正与复测（2026-12-09，M9 发布检查时测得）

代码基线：`feat/sk-tui` 的 M9 工作树，版本 1.45.0。工具链：Tauri CLI 2.10.0（npm 包 `@tauri-apps/cli`，它锁定 tauri-bundler 2.8.0），rustc 1.100.1，Ubuntu 22.04.5。复现脚本：`scripts/ci-verify-m9.sh`。

### Q1 更正：`[[bin]]` 的 `path` 决定 CLI 和 sk-tui 是否都进安装包

Q1 当时的结论是“已有的 `skills-manager-cli` 不需要 `[[bin]]` 也能进 deb，只有 sk-tui 需要”。**这只在那台机器的目录顺序下成立。** 同一棵树、只打 deb 的对照实验：

| `src-tauri/Cargo.toml` 的写法 | deb 的 `/usr/bin` |
|---|---|
| A：不写 `[[bin]]` | `skills-manager`、`sk-tui`（**没有 CLI**） |
| B：`[[bin]]` 只写 `name = "sk-tui"` | `skills-manager`、`sk-tui`（**没有 CLI**） |
| C：`name` + `path = "src/bin/sk-tui/main.rs"`（现状） | `skills-manager`、`skills-manager-cli`、`sk-tui` |

原因在 tauri-cli 2.10.0 的 `get_binaries`（`crates/tauri-cli/src/interface/rust.rs`，2.9.0–2.10.1 相同）：先收 Cargo.toml 里显式声明的 `[[bin]]`，再遍历 `src/bin/` 的每一项，判断“是否已有”的条件是

```rust
bin.name() == name || path.ends_with(bin.src_path().unwrap_or(&"".to_string()))
```

而 `Path::ends_with("")` 恒为真。于是只要列表里已经有一个不带 `src_path` 的二进制——只写 `name` 的 `[[bin]]`，或者这个循环自己刚加进去的那一个——后面的每个 `src/bin/` 条目都被当成重复而跳过。结果是：**`src/bin/` 下最多只有一个二进制进包，是哪个取决于目录的读取顺序。** M0 那台机器先读到 `skills-manager-cli.rs`，所以 CLI 进了包、sk-tui 没进；这次的容器先读到 `sk-tui/`，结果正相反。写法 C 里 sk-tui 是带着 `path` 声明的，对 `skills-manager-cli.rs` 的判断不受影响，所以两个都在，且与目录顺序无关。

上游 `dev` 分支已把判断改成 `src_path().is_some_and(|p| path.ends_with(p))`，2.10.0 和 2.10.1 都还没有。

对项目的影响：

- Cargo.toml 里 sk-tui 的 `[[bin]]` **必须同时保留 `name` 和 `path`**。删掉这一节，或者只留 `name`，都会让 CLI 或 sk-tui 之一从 deb、rpm、AppImage、`.app`、NSIS/MSI 里消失（它们都取同一份列表），而且没有任何构建会报错。注释已经改成这个意思。
- release workflow 的检查因此同时核对 CLI 和 sk-tui，deb 和 rpm 都查（M0 只验证了 deb；这次构建的 rpm 里同样有 `/usr/bin/sk-tui`）。
- `.app` 里的位置由 tauri-bundler 2.8.0 的 `macos/app.rs` `copy_binaries_to_bundle` 决定：列表里的每个二进制都复制到 `Contents/MacOS/<name>`。这把 Q1 里“推断”的那一条从源码上坐实了，但仍没有在 macOS 上实际构建过。

### Q3 复测：最终的包体积

同一棵树、同一工具链，构建两次，唯一差别是 `src/bin/sk-tui/` 是否存在（“添加前”同时去掉了它的 `[[bin]]`）：

| | 添加前 | 添加后 | 增量 |
|---|---:|---:|---:|
| `skills-manager_1.45.0_amd64.deb` | 25,688,474 | 29,612,820 | **+3,924,346（+15.28%）** |
| `skills-manager-1.45.0-1.x86_64.rpm` | 25,686,482 | 29,611,365 | **+3,924,883（+15.28%）** |
| `target/<triple>/release/sk-tui` | — | 10,412,400 | |
| `skills-manager-cli`（对照） | 26,083,808 | 26,083,808 | 0 |
| `skills-manager`（对照） | 51,925,440 | 51,925,440 | 0 |

“添加前”的大小与上游已发布的 v1.44.0（deb 25,415,844、rpm 25,415,116）相差不到 1.1%，可以作为基线可信的旁证。Q3 预计 sk-tui 会“接近 CLI（约 25 MB）”，实际是 10.4 MB：TUI 只链接了 `app_lib` 的一部分。压缩后的增量约 3.9 MB（约 3.7 MiB），macOS 的 `.dmg` / `.app.tar.gz` 和 Windows 安装包预计增加相近的量。

### Q2 复测：最终二进制的动态依赖

```
$ ldd target/x86_64-unknown-linux-gnu/release/sk-tui
        linux-vdso.so.1
        liblzma.so.5 => /lib/x86_64-linux-gnu/liblzma.so.5
        libgcc_s.so.1 => /lib/x86_64-linux-gnu/libgcc_s.so.1
        libm.so.6 => /lib/x86_64-linux-gnu/libm.so.6
        libc.so.6 => /lib/x86_64-linux-gnu/libc.so.6
        /lib64/ld-linux-x86-64.so.2
```

比 M0 的骨架多了 `liblzma.so.5` 和 `libm.so.6`（M2 之后开始调用 `app_lib`，带进了 libgit2 的依赖）。两者都是基础系统库，Debian/Ubuntu 的最小镜像里也有（dpkg 自己依赖 liblzma5）。仍然没有 GTK、WebKit、libsoup。

Q2 里没跑成的“干净容器里运行”这次用 chroot 补上（本机仍然没有 Docker，也挂不了 `/proc`）：一个只放了 loader、上述 4 个库和 `sk-tui` 的 chroot 里，`sk-tui --version` 输出 `sk-tui 1.45.0`。完整的会话需要 `/proc`（`std::env::current_exe()` 读 `/proc/self/exe`），所以部署那一步在隔离的 HOME 里跑，见 M9 的验收记录。
