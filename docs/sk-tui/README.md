# sk-tui 开发计划（总览）

> 交给 AI Agent（Codex 等）执行用。每个里程碑一个文件，可以单独交付。开始任何里程碑前，先读完本文件和对应的里程碑文件，并读仓库根目录的 `REVIEW.md`。
>
> 文中的行号对应 commit `240cc74`。代码变动后，以函数名为准。

## 1. 目标

新增一个终端交互工具 `sk-tui`：

1. 在任意目录执行 `sk-tui`，就为该目录（工作区）配置 skill。在用户主目录执行，则为各 agent 配置**全局** skill。
2. 配置逻辑与桌面端一致：可以直接应用 preset，也可以只为本工作区的某个 agent 配置。
3. TUI 只负责界面，落盘调用与 CLI 相同的 Rust API。复制还是软链接，跟随 skills-manager 的 `sync_mode` 设置及各 agent 的例外规则。
4. 为 `.agents/skills` 配置 skill，相当于一次为所有读取该目录的 agent 配置。

## 2. 已定决策（不要再改）

| # | 决策 | 含义 |
|---|---|---|
| D1 | 二进制名 `sk-tui` | 二进制名和 release 资产前缀都用 `sk-tui` |
| D2 | 注册工作区的逻辑与桌面端一致 | 直接调用 `commands::projects::add_project_internal`。它会在工作区创建 `.claude/skills` 和 `.claude/skills-disabled`，这是预期行为，界面上要提前告诉用户 |
| D3 | `.agents` 用方案 A | **只在项目模式下**，并且**只对 `.agents/skills` 目录组**放宽“读取方 agent 至少有一个已安装”的检查；“全部被用户禁用”仍然拒绝。全局模式不放宽：没有已安装、已启用的主目录 agent（默认是 Cline、Warp）时，这一行不可选。CLI 和桌面端行为不变 |
| D4 | 与 CLI 一样，随 skills-manager 发布（2026-12-07 调整） | 代码放在 `src-tauri/src/bin/sk-tui/`，是 `skills-manager` 包的附带二进制，随桌面安装包一起发布：deb/rpm 中位于 `/usr/bin`，macOS 在 `.app/Contents/MacOS/`，Windows 在安装目录。release 中还要像 CLI 一样，发布独立的 `sk-tui-<平台>` 资产，供没有安装桌面端的机器使用 |
| D5 | 桥接副本（2026-12-07） | 桌面端启动时，除了已有的 CLI 副本，也把 sk-tui 复制到 `~/.skills-manager/bin/`。sk-tui 用自己的 stamp `.sk-tui.version`，与 CLI 的 `.version` 互不影响。sk-tui 如果发现自己是桥接目录里的副本、但没有对应的 stamp，就拒绝运行。见 M8 |
| D6 | 在功能分支上开发（2026-12-07） | 所有 PR 先合并到 `feat/sk-tui`，M9 完成后再整体合入 `main`。见第 4 节“分支与合并流程” |

## 3. 架构

```
src-tauri/                         ← 桌面端包 skills-manager（不改为 workspace）
├── Cargo.toml                     + ratatui 依赖（M0）
├── src/
│   ├── core/workspace_ops.rs      ← M1 新增：从 CLI 二进制抽出的共享编排层
│   ├── core/cli_bridge.rs         ← M8：桥接副本同时发布 CLI 和 sk-tui，各用各的 stamp
│   ├── commands/projects.rs       ← M6：plan_project_deploy_with + ProjectDeployOptions
│   └── bin/
│       ├── skills-manager-cli.rs  ← M1 改为调用 workspace_ops，行为不变
│       └── sk-tui/                ← M0 新增：目录形式的多文件二进制，Cargo 自动识别为 `sk-tui`
│           ├── main.rs            参数解析、终端初始化和恢复、panic hook
│           ├── context.rs         M2 启动上下文识别（纯函数 + 薄 IO 层）
│           ├── backend/
│           │   ├── mod.rs         Backend trait、Snapshot、Batch、Preview、Outcome
│           │   ├── project.rs     项目模式：调用 workspace_ops / commands::projects
│           │   └── global.rs      全局模式：调用 workspace_ops / scenario_service
│           ├── model.rs           TargetRow / SkillRow / PresetRow / CellState
│           ├── changeset.rs       变更集与按 target 分批
│           ├── universal.rs       M6 .agents 相关的纯逻辑
│           ├── app.rs             状态机（输入 → 状态变化），不直接碰终端
│           ├── ui/                ratatui 渲染：layout、targets、skills、presets、modal、help
│           └── i18n.rs            zh / en 文案
```

下文中写的 `sk-tui/…` 路径，都指 `src-tauri/src/bin/sk-tui/…`。

和 CLI 一样，sk-tui 通过 `app_lib::…` 调用 lib。**两个二进制之间不能互相引用代码**，共享逻辑必须放进 lib，这正是 M1 的目的。

数据流：`App` 只通过 `Backend` trait 读写。`Backend` 的实现只调用 `app_lib` 的公开 API。**TUI 不直接写文件系统**，注册工作区和持久化设置除外，而且这两件事也是通过 `app_lib` 完成的。

## 4. 里程碑与 PR 划分

| 里程碑 | 文件 | 建议 PR | REVIEW.md 深度 |
|---|---|---|---|
| M0 预研与二进制骨架 | [M0-spike-and-skeleton.md](M0-spike-and-skeleton.md) | PR-A | Deep（改依赖 manifest，影响安装包内容） |
| M1 共享编排层抽取 | [M1-shared-workspace-ops.md](M1-shared-workspace-ops.md) | PR-B | Deep（纯移动，但涉及部署路径） |
| M2 启动上下文识别 | [M2-launch-context.md](M2-launch-context.md) | PR-C | Standard |
| M3 TUI 骨架（只读） | [M3-tui-skeleton.md](M3-tui-skeleton.md) | PR-C | Standard |
| M4 变更集、预览、执行 | [M4-changeset-preview-apply.md](M4-changeset-preview-apply.md) | PR-C | Deep（会写用户文件） |
| M5 Preset | [M5-presets.md](M5-presets.md) | PR-C | Deep |
| M6 `.agents` 通用目录 | [M6-universal-agents-dir.md](M6-universal-agents-dir.md) | PR-D | Deep（改了 `commands/projects.rs`） |
| M7 打磨 | [M7-polish.md](M7-polish.md) | PR-D | Standard |
| M8 桥接副本 | [M8-bridge-copy.md](M8-bridge-copy.md) | PR-E | Deep（启动时覆盖 home 下的文件） |
| M9 发布与文档 | [M9-release-and-docs.md](M9-release-and-docs.md) | PR-E | Deep（release workflow） |

依赖顺序：M0 → M1 → M2 → M3 → M4 → M5 → M6 → M7 → M8 → M9。M2 和 M3 之间没有代码依赖，可以并行。

### 分支与合并流程（决策 D6）

**为什么用功能分支**：sk-tui 放在 `src/bin/` 下。只要 M0 进入某个分支，从该分支发布的安装包里就会带上一个还没有功能的 sk-tui；M8 之后，桌面端还会把它复制到用户的 `~/.skills-manager/bin/`。所有工作都在 `feat/sk-tui` 上进行，main 就能在此期间照常发版，不受影响。

1. **建分支**（维护者，M0 开工前）：从最新的 main 创建 `feat/sk-tui`，并推送到 origin。
2. **每个 PR 的目标分支都是 `feat/sk-tui`**，不是 main：
   - Agent 从最新的 `feat/sk-tui` 拉出自己的工作分支，命名为 `tui/<里程碑>-<简述>`，例如 `tui/m0-skeleton`、`tui/m1-workspace-ops`。
   - 创建 PR 时显式指定目标分支：`gh pr create --base feat/sk-tui …`。
   - 一个 PR 合并之后，下一个 PR 才从更新后的 `feat/sk-tui` 拉分支。
3. **CI**：`test.yml` 的 `pull_request` 触发不限制目标分支，所以向 `feat/sk-tui` 提 PR 时，macOS、Windows、Linux 三个平台的测试都会运行，**以 PR 上的 CI 结果为准**。直接 push 到 `feat/sk-tui` 不会触发 CI，因为 push 触发只针对 main，所以不要直接往这个分支 push 代码。
4. **跟进 main**（维护者）：main 有新提交时，用 **merge** 的方式把 main 合进 `feat/sk-tui`。`feat/sk-tui` 是共享分支，**不要 rebase**，否则会改写已经合并的 PR 的历史。Agent 的工作分支可以 rebase 到最新的 `feat/sk-tui`。
   - **特别注意 M1**：M1 要从 `skills-manager-cli.rs` 中移走一批函数。如果 main 在此期间改过这些函数，合并时不要只是机械地解决冲突，要把 main 的改动应用到 `workspace_ops.rs` 中对应的函数上，然后重新运行一遍 M1 的黄金对比。M6 改动的 `commands/projects.rs` 也一样，要逐个确认冲突。
5. **最终合入 main**（PR-F，M9 完成后）：
   - 先把 main 合进 `feat/sk-tui`，确认 CI 全绿，再提 `feat/sk-tui → main` 的 PR。
   - 合并时使用 **merge commit，不要 squash**，以保留每个里程碑的提交，方便以后用 bisect 定位问题。仓库以前就用过 merge commit，比如 #571、#578。
   - 合并之前，按 M9 的验收标准在 fork 中完整跑一遍 release workflow。
   - 审查重点：合并 main 时的冲突处理，以及各个里程碑之间的衔接。各里程碑的代码本身在各自的 PR 中已经审过了。
6. **发版**：PR-F 合入 main 之后的第一次发版，才会带上 sk-tui。

## 5. 所有里程碑都要遵守的规则

1. **CLI 和桌面端的行为不变**。例外只有两个：M6 新增的选项（默认关闭），以及 M8 中桌面端启动时多发布一份 sk-tui（CLI 那份副本的文件名、stamp 和发布流程都不变）。CLI 的 `--json` 输出字段、顺序和错误 envelope 一律不改。
2. **测试不能碰真实 HOME 和真实库**：
   - 用 `SkillStore::new(&tmp.path().join("skills.db"))` 建临时库。
   - 用自定义 agent（`tool_service::set_custom_tools`）或 `custom_tool_paths` 设置，把 agent 的目录指向临时目录。设置了路径覆盖的 agent 一律视为已安装。
   - 库里的 skill 记录要显式写 `central_path`，参考 `skills-manager-cli.rs` 里 `mod project_tests` 的 `fixture()`。
   - **禁止**在测试里调用 `app_state::initialize_cli_store()`。
   - `central_repo::set_test_base_dir_override` 只在 lib 自己的 `cfg(test)` 下可用。编译二进制的测试时，lib 不是以 test 模式编译的，所以 sk-tui 的测试用不了它，不要依赖它。这一点和 CLI 的测试一样。
3. **依赖 HOME、环境变量或已安装 agent 的逻辑写成纯函数**，由调用方把 `home`、`cwd`、adapter 列表等作为参数传进来，这样才能测试。
4. **比较路径用 `dunce::canonicalize` 之后的 `Path`，不要比较字符串**。Windows 上会混用 `\` 和 `/`，参考 `commands/projects.rs` 中 `stored_project_path` 的注释。
5. 在 code 里 preset 叫 scenario，例如 `ScenarioRecord`、`get_skill_ids_for_scenario`。界面上一律显示“Preset”。
6. 每个 PR 都要运行：
   ```bash
   cargo test --manifest-path src-tauri/Cargo.toml                 # 全部测试：lib、CLI、sk-tui
   cargo test --manifest-path src-tauri/Cargo.toml --bin sk-tui    # 只跑 sk-tui（开发时用）
   cargo clippy --manifest-path src-tauri/Cargo.toml --bin sk-tui -- -D warnings
   ```
7. 提交信息沿用仓库风格：`feat(tui): …`、`refactor(cli): …`、`ci(release): …`。
8. 修改 `CHANGELOG.md` 时，必须同步修改 `CHANGELOG-zh.md`。前端测试会检查两份是否一致。
9. `.gitignore` 第 35 行忽略了整个 `docs/` 目录，仓库里只有 `docs/skill-format-detection-spec.md` 是强制加入的。新增或修改 `docs/sk-tui/` 下的文件（例如 `M0-findings.md`）后，要用 `git add -f` 才能提交。

## 6. 术语

| 术语 | 含义 | 代码对应 |
|---|---|---|
| 库 / library | skills-manager 的中心 skill 仓库 | `central_repo::skills_dir()`、`SkillRecord.central_path` |
| 工作区 / project | 已注册的项目目录 | `ProjectRecord`（`workspace_type` 为 `"project"` 或 `"linked"`） |
| 目录组 / target | 一个物理 skills 目录，以及所有读取它的 agent | 项目模式用 `commands::projects::ProjectAgentGroup`（`key`、`shared_by`、`skills_root`）；全局模式由 M3 按 `skills_dir()` 分组 |
| 通用目录 | 项目内的 `<proj>/.agents/skills`，或全局的 `~/.agents/skills` | M6 新增常量 `tool_adapters::UNIVERSAL_SKILLS_DIR` |
| 变更集 | 用户勾选后尚未执行的一组 (target, skill, 新增/移除) | `sk-tui/changeset.rs` |
| 同步状态 | 工作区副本与库内容的比较结果 | `ProjectSkillInfo.sync_status`：`in_sync`、`project_newer`、`center_newer`、`diverged`、`project_only` |

## 7. 本计划不包含的内容

- 在 TUI 里安装、更新、删除库中的 skill（用 CLI 或桌面端）。
- 在 TUI 里创建、编辑 preset 的成员。
- 修改 agent 的路径，或添加自定义 agent。
- git 备份相关的任何操作。

## 8. 待维护者决定的事项

- **安装包体积**：M0 的 Q3 会给出 sk-tui 让安装包增加了多少，由维护者确认是否可以接受。（M9 复测：deb 和 rpm 各增加 3.9 MB，+15.3%；sk-tui 二进制 10.4 MB。见 [M0-findings.md](M0-findings.md) 的“M9 更正与复测”。）
