# M8 桥接副本：把 sk-tui 复制到 `~/.skills-manager/bin/`

**PR**：PR-E（与 M9 一起提交）　**前置**：M7　**REVIEW 深度**：Deep（启动时会覆盖用户 home 下的文件；与库迁移的清理逻辑有关联）

## 目标

决策 D5 规定：桌面端启动时，除了已有的 CLI 桥接副本，**再发布一份 sk-tui** 到 `~/.skills-manager/bin/`。这样用户只要把这一个目录加入 PATH，在所有平台上都能直接运行 `sk-tui` 和 `skills-manager-cli`；macOS 和 Windows 上安装包里的那份二进制不在 PATH 上，正好由它补上。

## 开始前必须读的代码

- `src-tauri/src/core/cli_bridge.rs` **全文**，尤其是文件头 “Why the stamp file” 一节，以及三个现有测试。
- `skills/manage-skills/SKILL.md` 的第 1 步：agent 只根据 `.version` 和 `skills-manager-cli` 两个文件，判断 CLI 能用、`BRIDGE_BROKEN`，还是改用 PATH 上的 CLI。
- `src-tauri/src/core/central_repo.rs` 中的 `is_regenerable`：桥接目录里，`is_bridge_file` 认可的文件会被当成可以重新生成的文件，因此不会阻止库移回默认位置。
- `src-tauri/src/lib.rs:904` 附近：启动时在 `spawn_blocking` 中调用 `ensure_bridge`。

## 设计要点（为什么这么做）

1. **sk-tui 使用独立的 stamp：`.sk-tui.version`。**
   - `.version` 的含义已经被 `manage-skills` skill 固定为“CLI 的副本完整且可信”。如果让它同时担保 sk-tui，sk-tui 发布失败时就只能二选一：要么删掉 `.version`，agent 因此用不了 CLI；要么保留 `.version`，它就成了一个说谎的 stamp。
   - 所以两个二进制各自完成“作废 → 暂存 → 校验 → 替换 → 写 stamp”这一套流程，**互不影响**。CLI 先发布，sk-tui 后发布；任何一个失败，都只记录日志，不影响另一个。
2. **CLI 的行为、文件名和测试一律不变**：`skills-manager-cli[.exe]`、`.version`、`.skills-manager-cli[.exe].staged`，以及 `ensure_bridge` 的签名都保持原样。`manage-skills` skill **不改**。
3. **sk-tui 自己检查 stamp**。CLI 的 stamp 有 agent 在读，sk-tui 的 stamp 没人读，所以由 sk-tui 自己来检查：如果当前运行的正是桥接目录里的那份副本，就先确认 `.sk-tui.version` 存在、不为空，并且等于自己的版本号，否则拒绝运行。这和 CLI 防的是同一个风险（`cli_bridge.rs` 中提到的 #363）：一份没替换成功的旧副本，可能带着已经修复过的删除 bug。
4. **`--version` 必须始终能用**。发布时的 `verify()` 会对暂存的副本执行 `--version`，而暂存副本就在桥接目录里。clap 在解析参数时就会处理 `--version` 并退出，所以只要保证自检、打开 store、初始化终端都发生在 `Args::parse()` **之后**，就不会互相干扰。自检还要求文件名正好是 `sk-tui[.exe]`，所以暂存副本（`.sk-tui.staged`）本来也不会触发自检。

## 1. `core/cli_bridge.rs` 改动

### 1.1 把单个二进制的流程参数化

```rust
/// One binary the app publishes to `bridge_dir()`, with its own stamp.
struct BridgeBinary {
    /// File name in the bundle and in the bridge dir.
    file_name: &'static str,
    /// Stamp written last, removed first; see the module docs.
    stamp_name: &'static str,
}

const CLI: BridgeBinary = BridgeBinary {
    file_name: BRIDGE_BIN_NAME,          // 现有常量，不变
    stamp_name: ".version",              // 不变：manage-skills 读的就是它
};

const SK_TUI: BridgeBinary = BridgeBinary {
    file_name: if cfg!(windows) { "sk-tui.exe" } else { "sk-tui" },
    stamp_name: ".sk-tui.version",
};

impl BridgeBinary {
    fn path(&self) -> PathBuf { bridge_dir().join(self.file_name) }
    fn stamp_path(&self) -> PathBuf { bridge_dir().join(self.stamp_name) }
    fn staged_path(&self) -> PathBuf { bridge_dir().join(format!(".{}.staged", self.file_name)) }
}
```

把现有函数改成带 `bin: &BridgeBinary` 参数的通用版本：`bundled_*`、`read_stamp`、`invalidate_bridge`、`ensure_bridge_inner`、`publish_from`。**原来的无参函数保留为 CLI 的包装**，现有的三个测试和 `central_repo.rs` 中的调用都**不用改**：

| 保留（行为不变） | 新增的通用版本 |
|---|---|
| `pub fn bridge_path()` → `CLI.path()` | `fn binary_path(bin)` |
| `fn stamp_path()` → `CLI.stamp_path()` | — |
| `fn bundled_cli()` | `fn bundled(bin)` |
| `fn read_stamp()` | `fn read_stamp_of(bin)` |
| `fn invalidate_bridge()` | `fn invalidate(bin)` |
| `fn publish_from(source, version)` | `fn publish_binary_from(bin, source, version)` |

- 通用版本的函数体，必须是把现有函数体里的 CLI 常量替换成 `bin.*` 的**机械替换**。注释原样保留，包括三级回退的说明、`rename_retrying_sharing_violation`、Windows 的 `CREATE_NO_WINDOW`。
- 日志和错误文本中的 “CLI” 改为 `bin.file_name`，这样出错时能看出是哪个二进制。

### 1.2 `ensure_bridge`

```rust
pub fn ensure_bridge(app_version: &str) {
    for bin in [&CLI, &SK_TUI] {
        match ensure_binary(bin, app_version) {
            Ok(path) => log::info!("bridge: {} ready at {}", bin.file_name, path.display()),
            Err(e) => log::warn!("bridge: {} not available: {e:#}", bin.file_name),
        }
    }
}
```

- 签名不变，`lib.rs` 中的调用不用改，只需把那里的注释 “A ~15 MB copy” 更新为“两个二进制，各自只在版本变化时才复制”。
- 快速路径按二进制分别判断：stamp 等于当前版本并且文件存在，就直接跳过。所以平时启动时不会有任何复制。
- 某个构建里没有附带 sk-tui（例如 `tauri dev` 时没有构建它）时，`bundled(&SK_TUI)` 返回错误，只记一条 warn，与 CLI 的处理方式相同。

### 1.3 `is_bridge_file`

加入 sk-tui 的三个文件：`sk-tui[.exe]`、`.sk-tui.version`、`.sk-tui[.exe].staged`。这样库移回默认位置时，`central_repo::is_regenerable` 会把它们当成可以清理的文件，与 CLI 的文件一样。

### 1.4 供 sk-tui 自检的公开 API

```rust
#[derive(Debug, PartialEq, Eq)]
pub enum BridgeCopyStatus {
    /// `exe` is not the sk-tui in `bridge_dir()` (the bundle, cargo, a download).
    NotABridgeCopy,
    /// The bridge copy, and its stamp names `own_version`.
    Vouched,
    /// The bridge copy, but its stamp is absent, empty or names another version.
    Unvouched,
}

/// Whether the running sk-tui is the published bridge copy and may run.
/// Paths are compared after dunce::canonicalize, so a symlink on PATH that
/// points at the bridge copy counts as the bridge copy.
pub fn sk_tui_copy_status(exe: &Path, own_version: &str) -> BridgeCopyStatus;
```

判断规则：先对 `exe` 和 `SK_TUI.path()` 做 canonicalize，结果不相等就返回 `NotABridgeCopy`；两者都 canonicalize 失败时，也按 `NotABridgeCopy` 处理。相等时，再看 `read_stamp_of(&SK_TUI)` 是否等于 `own_version`，等于返回 `Vouched`，否则返回 `Unvouched`。

## 2. sk-tui 改动（`sk-tui/main.rs`）

在 `Args::parse()` **之后**、`initialize_cli_store()` **之前**加入：

```rust
let exe = std::env::current_exe()?;
if app_lib::core::cli_bridge::sk_tui_copy_status(&exe, env!("CARGO_PKG_VERSION"))
    == BridgeCopyStatus::Unvouched
{
    eprintln!("{}", tr(lang, Key::BridgeCopyUnvouched));   // 见下
    std::process::exit(2);
}
```

文案（中英两种都要有，加入 i18n 的 `Key`）：

> 这份 sk-tui（`~/.skills-manager/bin/sk-tui`）没有完整发布，或者来自旧版本的 Skills Manager，因此不会运行。请先打开一次 Skills Manager 桌面端，它会重新发布这份副本。

注意，这一步发生在打开 store 之前，此时还拿不到桌面端的语言设置，所以只能用 `--lang` 或环境变量 `LANG` 判断语言。可以直接调用 `detect_lang(flag, None, env)`，其中 app 设置那一项传 `None`。

## 3. 测试（写在 `cli_bridge.rs` 的 `mod tests` 中，仅 `cfg(unix)`，沿用现有测试的写法）

在 `fake_cli` 旁边加一个 `fake_tui(dir, reports)`，它生成一个脚本，输出 `sk-tui <reports>`。

| # | 测试 | 断言 |
|---|---|---|
| B1 | 两个都发布成功：分别对 CLI 和 sk-tui 执行一次 `publish_binary_from`（使用各自的 fake） | `bridge_dir()` 中有 `skills-manager-cli` 和 `sk-tui`；`.version` 与 `.sk-tui.version` 的内容都是 `9.9.9` |
| B2 | sk-tui 发布失败，CLI 不受影响：先让两者都成功发布 9.9.9，再用一个无法运行的文件把 sk-tui 发布为 9.9.10 | 发布 sk-tui 返回 Err；`.sk-tui.version` 已被作废；`.version` 仍然是 `9.9.9`，`skills-manager-cli` 仍然存在 |
| B3 | CLI 发布失败，sk-tui 照常发布 | 与 B2 对称：`.version` 被作废，`.sk-tui.version` 已写入 |
| B4 | `is_bridge_file` | 对 CLI 和 sk-tui 的 6 个文件名都返回 true；对 `other`、`.sk-tui.version.bak` 返回 false |
| B5 | `sk_tui_copy_status` | 不在桥接目录中的路径 → `NotABridgeCopy`；桥接副本且 stamp 匹配 → `Vouched`；stamp 缺失、为空或版本不同 → `Unvouched`；指向桥接副本的软链接 → 与它指向的副本相同 |
| B6 | 现有的三个测试 | **不修改**，并且全部通过 |

另外，在 `central_repo.rs` 的 `migration_clears_regenerable_leftovers_and_records_repoint` 测试中，在已有的 CLI 桥接文件旁边，再写入 `sk-tui` 和 `.sk-tui.version` 两个文件，断言迁移仍然返回 `Proceed`。

sk-tui 这一侧：对自检做一个手动验证就够了，见验收标准。`sk_tui_copy_status` 的逻辑已经由 B5 覆盖。

## 4. 涉及的文件

- `src-tauri/src/core/cli_bridge.rs`
- `src-tauri/src/core/central_repo.rs`：只改上面提到的那个测试
- `src-tauri/src/lib.rs`：只改注释
- `src-tauri/src/bin/sk-tui/main.rs`、`i18n.rs`

**不改**：`skills/manage-skills/SKILL.md`，CLI 二进制。

## 验收标准

- [x] `cargo test --manifest-path src-tauri/Cargo.toml` 通过，B1–B6 都在。（以非 root 用户运行；root 下仍只有那条依赖权限语义的旧测试失败，见验收记录。B7、E 是额外加的。）
- [x] `git diff` 中，现有三个桥接测试和 `manage-skills/SKILL.md` 都没有改动。
- [x] 手动验证（Linux，用 release 和 debug 两种构建启动桌面端；无显示器的容器里用 Xvfb，见验收记录）：
  1. 启动后，`ls -la ~/.skills-manager/bin` 中能看到 `skills-manager-cli`、`.version`、`sk-tui` 和 `.sk-tui.version`。日志中两个二进制都显示 `ready`。
  2. `~/.skills-manager/bin/sk-tui --version` 输出当前版本号；在一个仓库中运行它，能正常进入界面。
  3. 执行 `: > ~/.skills-manager/bin/.sk-tui.version` 把 stamp 清空，再运行 sk-tui，应当出现拒绝运行的提示，退出码为 2。此时 `--version` 仍然可以用。
  4. 重启桌面端：stamp 恢复，sk-tui 可以运行；`.version` 自始至终都没有变化，也就是说 CLI 不受影响。
- [ ] Windows CI 通过，能覆盖到 `.exe` 文件名的分支。（待 PR 的 CI；B4、B5 和 `central_repo` 的迁移测试不限平台。）

## 实现记录（2026-12-09，M8 实现）

### 实现时决定的事项（与上文有出入，供 review）

1. **保留的无参包装只有测试用到的三个**。`read_stamp`、`invalidate_bridge`、`publish_from` 原样保留为 CLI 的包装，但都标了 `#[cfg(test)]`：改造之后非测试代码里已经没有它们的调用者，不加就是 dead code。`bridge_path()` 仍是 `pub`（`central_repo.rs` 的测试在用），实现为 `CLI.path()`。1.1 的表里把 `bundled_cli()` 也列在“保留”一栏，但它和 `ensure_bridge_inner()`、`stamp_path()` 一样，调用点都换成了通用版本（`bundled(&CLI, dir)`、`ensure_binary(&CLI, ..)`、`CLI.stamp_path()`），再留一层包装只是 dead code，所以没有留。`cli_command` 改名为 `bridge_command`，两个二进制共用。
2. **`bundled(bin, dir)` 的第二个参数是目录**。app 二进制所在的目录由 `bundled_dir()`（原 `bundled_cli` 里读 `current_exe()` 的那一半）解出；`ensure_bridge` 对每个二进制各走一遍 `bundled_dir().and_then(|dir| ensure_binary(bin, &dir, version))`，bundle 里缺哪个文件就只记它自己的 warn，与 1.2 的要求一致。这样做是为了让快速路径（`ensure_binary`）能用一个临时目录当 bundle 来测（下面的 B7），不用往 `target/` 里写文件。
3. **日志统一为 `bridge: <file_name> …`**（`ready at`、`not available`、`published`、`could not remove`、`could not truncate`），错误文本里的 “CLI” 换成 `bin.file_name`。`lib.rs` 里那条 `startup: cli bridge step done` 没有改。
4. **测试的范围比第 3 节的表大**：
   - B4、B5 **不限平台**：文件名都从 `CLI` / `SK_TUI` 取，Windows CI 因此会跑到 `sk-tui.exe`、`.sk-tui.exe.staged` 这一支；B5 只有软链接那一段是 `cfg(unix)`。B1–B3 的 fake 是 shell 脚本，所以是 `cfg(unix)`。
   - 新增 **B7** `ensure_binary_skips_a_current_copy_and_decides_per_binary`：快速路径按二进制分别判断。两个都 current 时一次启动不复制任何文件；CLI 的 stamp 没了只重新发布 CLI；有 stamp 没文件也不算 current；版本变化时两个都重新发布；bundle 里没有 sk-tui（`tauri dev`）时报 `does not ship sk-tui`，已发布的副本和它的 stamp 原样不动。
   - 新增 **E** `the_real_binaries_publish_through_ensure_bridge`（`#[ignore]`）：把真实的两个二进制放到 lib 测试可执行文件旁边（也就是 app 二进制旁边），直接跑 `ensure_bridge`，断言两个 stamp、目录里正好四个文件、两份副本都能 `--version`，以及日志里两个都是 `ready`。它读的是进程的 `HOME`（`ensure_bridge` 就是从 `HOME` 解出桥接目录的，所以没有用 `TestHome`），为此加了闩：`HOME` 必须等于 `SKILLS_MANAGER_BRIDGE_E2E_HOME` 指定的目录，否则直接失败。
   - 测试公共代码：`TestHome`（持 `test_base_dir_lock`、把 `bridge_dir()` 指到临时 HOME，`Drop` 时在持锁状态下复位）、`entry_names`（排序后的文件名，用来断言“没有留下别的东西”）。现有三个测试和 `fake_cli` 一个字符都没动。
   - `central_repo.rs` 那个测试里，sk-tui 的文件名用 `format!("sk-tui{}", std::env::consts::EXE_SUFFIX)`，Windows 上是 `sk-tui.exe`；写死 `sk-tui` 的话，那边的 CI 会因为 `is_bridge_file("sk-tui")` 为 false 而失败。
5. **文案**：拒绝运行的提示里，路径不带反引号（第 2 节里的反引号是 Markdown 的代码格式；i18n 里其他文案的路径也都直接写）。英文文案是新写的。`current_exe()` 失败时按第 2 节的写法直接 `?` 退出，不放过。
6. 验收脚本 `scripts/ci-verify-m8.sh`（做法同 M4–M7 的脚本，一次性，Linux）。

### 验收记录（2026-12-09）

在功能分支上开发，尚未提 PR。本机是 root 用户的容器，没有显示器：单元测试以非 root 用户重跑了一遍，桌面端在 Xvfb 里启动，真终端的项用脚本在 pty 里执行。全程使用隔离的 HOME。

- 测试（`cargo test --manifest-path src-tauri/Cargo.toml`，以非 root 用户运行，并用 `GIT_CONFIG_COUNT` 关掉这台机器 `/etc/gitconfig` 强制的 GPG 签名——签名代理在会话中途开始返回 403，与代码无关）：lib **723 过、0 失败、8 忽略**（M7 时 713 过、7 忽略；M8 新增 B1–B5、B7 共 6 个，后续修复又加 B8、B9，E 是第 8 个被忽略的），sk-tui 210 过，CLI 25 过。`core::cli_bridge::tests` 9 个全过，其中 3 个是原有的。
  - 以 root 运行时，仍然只有 `a_bridge_that_cannot_be_invalidated_blocks_the_publish` 失败，失败的还是 HEAD 里的同一条语句（`set_permissions(&stamp, 0o600).unwrap()`：root 无视目录的写保护，stamp 已经被删掉了），与 M7 的记录一致；B1–B5、B7–B9、E 不依赖权限语义，root 下也过。
  - 逐个去掉实现中的对应部分，新测试会变红：sk-tui 与 CLI 共用 `.version` → B1、B2、B3 和 `central_repo` 的迁移测试失败；`is_bridge_file` 只认 CLI → B4 和迁移测试失败；自检不比较版本 → B5 失败；自检不做 canonicalize → B5 的软链接部分失败；`run_version` 不重试 → B8 报 `Text file busy (os error 26)`，B9 不到 1 ms 就放弃。
- clippy（rustc 1.100）：`cli_bridge.rs`、`central_repo.rs`、`lib.rs`、`sk-tui/main.rs`、`sk-tui/i18n.rs` 没有告警。`cargo clippy --bin sk-tui -- -D warnings` 仍然过不了，卡在 lib 和 sk-tui 既有代码在新工具链下的告警上（同 M7 的记录），本次没有新增。rustfmt：新增代码符合格式；`cli_bridge.rs` 里剩下的 3 处、`central_repo.rs` 里的 9 处都是 HEAD 就有的行，没有动。
- `git diff`：现有三个桥接测试和 `fake_cli` 逐字未变，`manage-skills/SKILL.md`、CLI 二进制的代码未变。`grep -rn "fs::remove\|fs::write\|create_dir" src-tauri/src/bin/sk-tui`：测试代码之外为空（stamp 是通过 lib 读的）。
- 桌面端真实启动（debug 和 release 两种构建，各自的隔离 HOME，`xvfb-run`）：
  - 全新 HOME 下的第一次启动（debug 构建 1 次，release 构建 6 次），日志依次是 `bridge: skills-manager-cli published 1.45.0 to …`、`bridge: skills-manager-cli ready at …`、`bridge: sk-tui published 1.45.0 to …`、`bridge: sk-tui ready at …`；`ls -la ~/.skills-manager/bin` 正好是四个文件。release 构建（26 MB + 10 MB）整步 18 ms，这些启动里没有 ERROR/WARN。release 构建的第一次启动例外，见下面 “Text file busy” 那一条。
  - 把 `.sk-tui.version` 清空后，桥接目录里的 sk-tui 以退出码 2 拒绝运行（`--lang zh` 和 `LANG` 两种语言都试过），`--version` 照常输出 `sk-tui 1.45.0`、退出 0。
  - 再启动桌面端：日志里 CLI 只有 `ready`（快速路径，没有复制），sk-tui 重新 `published` 并 `ready`；`.version` 和 `skills-manager-cli` 的 inode、大小、mtime 与第一次启动后完全相同。第三次启动两个都走快速路径，0 ms。
- 真终端（`sh scripts/ci-verify-m8.sh`，`RESULT: M8 acceptance PASS`，27 项全过；帧转储和日志在 `/tmp/sk-tui-m8.*/`）：
  - P：用真实的两个二进制跑 `ensure_bridge`（测试 E），目录里正好四个文件，两个 stamp 都是 `1.45.0`。
  - V：桥接目录里的 `sk-tui --version` 输出 `sk-tui 1.45.0`，退出 0。
  - R：从桥接目录在工作区里启动 sk-tui，第一帧是 “Loading…”，随后是完整的界面（Targets 里的 `.claude/skills (Claude Code)`、Skills 里的 alpha、Presets），`?` 弹出按键帮助，`q` 退出 0。
  - U：清空 stamp 后，`--print-context`、`--lang zh --print-context` 和不带参数的启动都是退出 2、提示在 stderr、stdout 为空；`--version` 仍然可用；CLI 副本照常运行，`.version` 没有变。
  - S：再跑一次桥接步骤，stamp 恢复，sk-tui 能进入界面；`.version` 与 CLI 副本的 inode、大小、mtime、内容都没有变。第三次步骤两个都不复制。
- **“Text file busy”问题：查清了原因，并在 M8 的提交之后单独修掉（`fix(bridge)` 那一个提交）**。release 构建的第一次启动里，CLI 那份副本发布失败过一次——`could not run …/.skills-manager-cli.staged: Text file busy (os error 26)`。
  - **不是别的程序在动这个文件**：用 inotify 监视桥接目录、同时以每秒约 2000 次的频率扫 `/proc/*/fd`，单独跑桥接步骤 3000 轮（6000 次发布），暂存文件上的 open/close 事件恰好各是发布流程自己的那几次，没有任何别的进程打开过它。
  - **原因在桌面端自己的进程树里**。strace 启动过程可以看到，应用的其他线程在启动阶段不断 `fork()` 出短命的子进程（GLib 的 `g_spawn`：这台无 D-Bus 会话的机器上是反复尝试 `dbus-launch`，每个子进程从 `fork` 到 `execve` 活 1.5–4 ms；WebKit 的两个进程则是 vfork）。`fork` 出来的子进程在这几毫秒里持有从父进程继承来的整张 fd 表，其中包括 `fs::copy` 正在写入暂存副本的那个写句柄；在 Linux 上只要还有任何进程以写方式打开着一个文件，内核就拒绝 `execve` 它（XNU/macOS 没有这条检查，见下面的测试一条）。发布线程在拷贝结束、关掉自己的那一份句柄之后马上去执行暂存副本，如果有子进程恰好在拷贝期间 `fork` 出来、这时还没 `execve`，就得到 `ETXTBSY`。
  - **可以稳定复现**：用 `LD_PRELOAD` 注入一个每毫秒 `fork` 一个存活 3 ms 的子进程的线程（模拟启动阶段的 `g_spawn`），并把两个二进制放在 tmpfs 上，让暂存拷贝是一次真实的约 250 ms 的拷贝。修复前 6 次启动中 5 次失败（12 次发布中 7 次）。其中一次的 syscall 时间线：`openat(.skills-manager-cli.staged, O_WRONLY)` → `copy_file_range` 251 ms → 另一线程 `fork()`（子进程继承 fd 30）→ 发布线程 `close(30)` → 2 ms 后 `execve(…staged)` 返回 `ETXTBSY`，此时那个子进程还要再活约 2.5 ms。
  - **为什么之前只见到一次**：这台机器的文件系统上 `copy_file_range` 是 reflink，26 MB 的拷贝 50 µs 就结束，窗口极小，此前约 90 次桌面端启动、不到 200 次发布里只撞上一次。在 ext4 这类文件系统上拷贝是真实的，安装或升级后的第一次启动（缓存是冷的，拷贝更长）又恰好与这些 `fork` 同时发生，窗口应当大得多。
  - **影响面**：`verify` 这段代码与 HEAD 相同，是 CLI 桥接本来就有的竞争；M8 之后 sk-tui 的发布也走它。失败时的表现符合设计（stamp 缺失，下次启动补发），但 agent 会在那次启动之后拿到 `BRIDGE_BROKEN`。
  - **修复**：`verify` 改为调用 `run_version`，遇到 `ETXTBSY` 就像 `rename_retrying_sharing_violation`（#487）那样等 200 ms 再试，最多 10 次，每次等之前记一条 info 日志；其他错误，或者等满之后仍被占用，照原来的方式报错。Windows 没有这个语义（那边对应的是 rename 的 sharing violation，已有重试），没有改。
  - **测试**：B8 `verify_waits_out_a_staged_copy_still_held_open_for_writing`：测试自己以写方式打开暂存副本，600 ms 后才放开，`verify` 必须等到那时才成功，且版本比较照旧；B9 `verify_gives_up_on_a_staged_copy_held_open_for_good`：一直不放，`verify` 在等满 1.8 s 之后以 `Text file busy` 报错，放开后又能运行。去掉重试后 B8 立即报 `Text file busy (os error 26)`，B9 不到 1 ms 就返回。两个测试都是 `cfg(target_os = "linux")`：GitHub 的 macOS runner 上它们一开始失败（`verify` 在持有者还没放开时就 12 ms 返回了，一直不放也能跑成功），说明 XNU 并不会因为文件被写方式打开而拒绝 `exec`，那里没有可等的东西；`run_version` 在 macOS 上永远看不到 `ETXTBSY`，行为与直接调用相同，无需改动。
  - **复测**：同样的注入条件下，修复后的 release 构建启动 4 次全部把两个二进制发布成功，其中 2 次日志里出现 `bridge: …/.sk-tui.staged is still open for writing elsewhere, waiting to run it (1/10)`，随后 `published`、`ready`。
- 没有做：Windows CI（待 PR；B4、B5 和 `central_repo` 的迁移测试不限平台，会覆盖到 `.exe` 的分支），macOS 上的手动验证。
