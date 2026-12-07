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

- [ ] `cargo test --manifest-path src-tauri/Cargo.toml` 通过，B1–B6 都在。
- [ ] `git diff` 中，现有三个桥接测试和 `manage-skills/SKILL.md` 都没有改动。
- [ ] 手动验证（Linux 或 macOS，用 release 构建并启动桌面端）：
  1. 启动后，`ls -la ~/.skills-manager/bin` 中能看到 `skills-manager-cli`、`.version`、`sk-tui` 和 `.sk-tui.version`。日志中两个二进制都显示 `ready`。
  2. `~/.skills-manager/bin/sk-tui --version` 输出当前版本号；在一个仓库中运行它，能正常进入界面。
  3. 执行 `: > ~/.skills-manager/bin/.sk-tui.version` 把 stamp 清空，再运行 sk-tui，应当出现拒绝运行的提示，退出码为 2。此时 `--version` 仍然可以用。
  4. 重启桌面端：stamp 恢复，sk-tui 可以运行；`.version` 自始至终都没有变化，也就是说 CLI 不受影响。
- [ ] Windows CI 通过，能覆盖到 `.exe` 文件名的分支。
