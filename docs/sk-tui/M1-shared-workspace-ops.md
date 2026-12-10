# M1 共享编排层抽取（CLI → lib）

**PR**：PR-B（单独提交，只包含本里程碑）　**前置**：M0 已合并　**REVIEW 深度**：Deep

## 目标

把 `src-tauri/src/bin/skills-manager-cli.rs` 中的部署编排代码，**原样移动**到 lib 的新模块 `app_lib::core::workspace_ops`，让 sk-tui 能调用与 CLI 完全相同的代码。

**这是纯移动，行为不能有任何变化**：错误文案、JSON 字段及顺序、审计日志、校验逻辑都保持原样。

## 为什么需要这一步

这些逻辑现在只存在于 CLI 二进制里：项目解析、skill/preset 解析、全局部署、部署后校验、审计日志、项目部署报告。sk-tui 虽然也在 `src/bin/` 下，但 Cargo 的两个二进制之间不能互相引用代码，只能共享 lib。如果 sk-tui 自己再实现一遍，两边迟早会不一致。

## 要移动的内容（行号对应 commit `240cc74`）

| 项 | 当前位置 | 移动后的可见性 | 说明 |
|---|---|---|---|
| `struct SkillDeploymentReport` | L534 | `pub struct`，字段 `pub` | 保留 derive、doc 注释、`#[serde(skip_serializing_if…)]` |
| `struct DeploymentVerification` | L549 | 私有 | 只有 `verify_deployment_state` 使用 |
| `struct PresetDeploymentReport` | L591 | `pub struct`，字段 `pub` | 同上 |
| `struct ProjectTargetReport` | L3328 | `pub struct`，字段 `pub` | |
| `struct ProjectDeploymentReport` | L3339 | `pub struct`，字段 `pub` | |
| `fn resolve_skill_references` | L1280 | `pub` | |
| `fn run_skill_deployment` | L1300 | `pub` | |
| `fn verify_deployment_state` | L1414 | 私有 | |
| `fn resolve_skill` | L1543 | `pub` | CLI 的 show、export 等命令也会用到 |
| `fn select_preset_agents` | L2941 | `pub` | |
| `fn select_agent_keys_for_removal` | L2980 | `pub` | |
| `fn run_preset_deployment` | L3087 | `pub` | |
| `fn resolve_scenario` | L3243 | `pub` | |
| `fn resolve_project` | L3446 | `pub` | |
| `fn project_skill_selection` | L3562 | `pub` | |
| `fn dedup_keys` | L3580 | 私有 | |
| `fn deploy_to_project` | L3590 | `pub` | |
| `fn undeploy_from_project` | L3659 | `pub` | |
| `fn map_app_err` | L3885 | **复制**一份私有的到 workspace_ops | CLI 其他地方也在用，CLI 保留原来那份 |

**不移动的内容**（继续留在 CLI）：`error_envelope`、`print_json`、`list_projects`、`show_project`、`add_project`、`import_from_project`、`preset_status`、`preset_info_for`、所有 `run_*` 命令分发函数、`reject_skills_root_for_projects`。

## 步骤

1. 新建 `src-tauri/src/core/workspace_ops.rs`，并在 `src-tauri/src/core/mod.rs` 中按字母序加入 `pub mod workspace_ops;`。
2. 文件头写模块文档：
   ```rust
   //! Deployment orchestration shared by `skills-manager-cli` and `sk-tui`:
   //! resolving skill / preset / project references, deploying to agents'
   //! global directories and to project workspaces, verifying the result and
   //! writing the audit log. Moved verbatim from the CLI binary; the CLI's
   //! JSON output is built from the report types defined here.
   ```
3. 逐个剪切上表中的项，粘贴到新文件。只做以下机械性修改：
   - `app_lib::` 改为 `crate::`。
   - CLI 中的 `project_cmd::` 别名对应 `crate::commands::projects`，在新文件里用 `use crate::commands::projects as project_cmd;` 保持同一个别名，这样函数体可以一行不改。
   - `tool_service`、`tool_adapters`、`scenario_service`、`sync_engine`、`AuditDraft`、`SkillStore` 等改为 `crate::core::…` 路径。
   - 可见性按上表设置。
4. 在 CLI 文件顶部加：
   ```rust
   use app_lib::core::workspace_ops::{
       deploy_to_project, project_skill_selection, resolve_project, resolve_scenario,
       resolve_skill, resolve_skill_references, run_preset_deployment, run_skill_deployment,
       select_agent_keys_for_removal, select_preset_agents, undeploy_from_project,
       PresetDeploymentReport, ProjectDeploymentReport, ProjectTargetReport,
       SkillDeploymentReport,
   };
   ```
   如果有函数被移走后 CLI 不再使用，就从 `use` 中去掉，以消除 unused 警告。
5. CLI 的 `#[cfg(test)] mod tests` 和 `mod project_tests` 都通过 `use super::*;` 引用这些函数，**测试代码不用改**，也不要移动。
6. 编译时如果遇到 `pub fn` 暴露了私有类型（private type in public interface），把该类型也改为 `pub`，并在 PR 描述中列出来。
7. 运行 `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets`。不能出现新的警告。

## 行为不变的验证

### A. 单元测试

```bash
cargo test --manifest-path src-tauri/Cargo.toml
```
测试数量与目标分支 `feat/sk-tui` 相同，并且全部通过。

### B. 黄金对比（Linux，在 PR 描述中贴出结果）

分别构建目标分支 `feat/sk-tui` 和本分支的 CLI，在同一份隔离的 HOME 快照上执行相同的命令序列，比较输出。M0 没有改动 CLI，所以拿 `feat/sk-tui` 作为基准，等同于拿 main 作为基准。

```bash
#!/usr/bin/env bash
# usage: golden.sh <old-cli> <new-cli>
set -euo pipefail
OLD=$(realpath "$1"); NEW=$(realpath "$2")
T=$(mktemp -d); W="$T/world"
export HOME="$W/home"
mkdir -p "$HOME" "$W/repo" "$W/agent" "$W/fx/demo" "$W/fx/other"
printf -- '---\nname: demo\ndescription: d\n---\n# demo\n'   > "$W/fx/demo/SKILL.md"
printf -- '---\nname: other\ndescription: o\n---\n# other\n' > "$W/fx/other/SKILL.md"
"$OLD" --json agents add-custom test-agent --path "$W/agent" --project-path .test/skills >/dev/null
"$OLD" --json skills install "$W/fx/demo" --local  >/dev/null
"$OLD" --json skills install "$W/fx/other" --local >/dev/null
"$OLD" --json presets create Demo >/dev/null
"$OLD" --json presets add-skill Demo demo other >/dev/null
"$OLD" --json projects add "$W/repo" >/dev/null
cp -a "$W" "$T/snap"

run() {  # $1 = binary, $2 = output file
  rm -rf "$W"; cp -a "$T/snap" "$W"
  local b=$1
  {
    "$b" --json skills deploy demo --agent test-agent --dry-run
    "$b" --json skills deploy demo --agent test-agent
    "$b" --json skills undeploy demo --agent test-agent
    "$b" --json presets deploy Demo --agent test-agent --dry-run
    "$b" --json presets deploy Demo --agent test-agent
    "$b" --json presets undeploy Demo --agent test-agent
    "$b" --json projects deploy "$W/repo" demo --agent test-agent --dry-run
    "$b" --json projects deploy "$W/repo" --preset Demo --agent test-agent
    "$b" --json projects deploy "$W/repo" demo --agent test-agent
    "$b" --json projects undeploy "$W/repo" --preset Demo --dry-run
    "$b" --json projects undeploy "$W/repo" demo --agent test-agent
    "$b" --json projects deploy "$W/repo" nope --agent test-agent || true
    "$b" --json projects deploy "$W/nowhere" demo --agent test-agent || true
    "$b" --json skills deploy demo --agent no-such-agent || true
  } >"$2" 2>&1
  find "$W/repo" "$W/agent" -mindepth 1 | sort >>"$2"
}
run "$OLD" "$T/old.txt"
run "$NEW" "$T/new.txt"
diff -u "$T/old.txt" "$T/new.txt" && echo "GOLDEN: IDENTICAL"
```

- 只能在 Linux 上运行，因为脚本通过 `HOME` 隔离库和设置。
- 如果某条命令在**旧**二进制上就已经失败，给它加上 `|| true`，保留它的输出继续比较，并在 PR 中注明。

验收：输出 `GOLDEN: IDENTICAL`。如果有差异，先查明原因（比如 HashSet 的遍历顺序在两次运行之间本来就不稳定）。如果确认不是本次改动引起的，在 PR 中说明；否则就必须修复。

### C. 审阅辅助

在 PR 描述中附上以下命令，方便审阅者确认改动只是移动：

```bash
git diff --color-moved=dimmed-zebra feat/sk-tui -- src-tauri/src/bin/skills-manager-cli.rs src-tauri/src/core/workspace_ops.rs
```

## 验收标准

- [ ] 三个平台的 CI 全绿，测试数量不变。
- [x] 黄金对比结果为 IDENTICAL。
- [x] `workspace_ops` 中除表中注明“私有”的项之外，其余都是 `pub`，报告结构的字段都是 `pub`。
- [x] 函数体与移动前逐行一致；唯一允许的差异是 `use` 路径和可见性。

### 验收记录（2026-12-09 review）

- 黄金对比在 CNB 云端重跑：build `cnb-ou4-1k9cbe43a`（临时分支 `tui/m0-m2-verify`，`scripts/ci-golden-m1.sh` 为本文件黄金脚本的逐字副本），OLD = `09a9e62`（M1 之前的 feat/sk-tui 顶端，即 `a2829b7^`）、NEW = `bcf0a36`，输出 `GOLDEN: IDENTICAL`。
- 静态核对：从 CLI 移出的 742 行在 `workspace_ops.rs` 中逐字再现，仅有的差异是 `pub` 关键字与 `app_lib::` → `crate::`；四个报告结构的字段顺序不变（serde 字段顺序即 JSON 字段顺序）；`map_app_err` 按计划复制而非移动，CLI 保留自己那份；CLI 的 `mod tests` / `mod project_tests` 一行未动。
- clippy：`--bin sk-tui` 的全部 33 条警告都位于 M1 未触碰的既有 lib 文件（`commands/`、`core/`），`workspace_ops.rs` 与 `src/bin/sk-tui/` 均为零。
- CI：CNB Linux 流水线绿，测试数不变（718 + 25 = 743，与 M0 合并后相同）；但三个平台的 CI 至今没有任何 macOS/Windows 记录，第一项因此未勾，见 M0-findings 的「验收状态」。


## 不做

- 不重命名任何函数，不拆分或合并参数。
- 不给函数加新参数。M6 会另外加 `*_with` 变体，原函数保持不变。
- 不改动任何错误文案。
