# M7 打磨

**PR**：PR-D　**前置**：M6　**REVIEW 深度**：必做项为 Standard；可选项 O1、O2 会改动 `commands/projects.rs`，为 Deep

## 必做项

### 7.1 搜索 `/`

- 按 `/` 后，底部进入输入状态。随输入**实时**过滤 Skills 栏：按名称和描述匹配，子串匹配，不区分大小写。
- `Enter` 保留当前过滤条件，回到列表；`Esc` 清除过滤条件。
- Skills 栏标题显示为 `Skills  12/128  筛选: pdf`。
- 过滤只影响显示。变更集中被隐藏的 pending 项保持不变，页脚的计数照常统计。

### 7.2 标签筛选 `t`

- 先阅读 `src/components/TagFilterPills.tsx` 和 `src/views/MySkills.tsx` 中的标签筛选逻辑，**沿用桌面端的语义**：多选标签时是“任一”还是“全部”匹配，以及“无标签”选项如何处理。在 PR 中写明你确认的语义。
- 弹窗列出 snapshot 中出现过的所有标签，加上“无标签”一项。用 `Space` 多选，`Enter` 应用，`Esc` 取消。
- 和搜索可以同时生效，两者是“与”的关系。

### 7.3 Skill 详情 `Enter`（Skills 栏）

弹窗内容（只读）：

- 名称、描述、标签、来源（`source_type`，以及 `source_ref`）、库路径（`central_path`）。
- **全部** targets 上的状态，不只是当前选中的：已部署或未部署、同步状态、link 或 copy、是否处于禁用槽。
- `SKILL.md` 的前 40 行，用 `std::fs::read_to_string(central_path/SKILL.md)` 读取，超出部分截断。这里只读不写，不违反 M4 的规则。

### 7.4 帮助 `?`

- 按焦点所在的位置（Targets、Skills、Presets、预览弹窗）分组，列出全部按键。
- 在帮助页底部用两行说明：项目模式和全局模式分别是什么；`.agents` 通用目录是什么。

### 7.5 i18n 补全

- 界面上的所有文字都通过 `i18n::tr(lang, Key)` 获取，**代码中不写字面字符串**。错误信息例外：来自 lib 的错误文本原样显示，不翻译。
- `Key` 枚举配一个 `const ALL: &[Key]`，再写一个测试：遍历 `ALL`，检查 zh 和 en 都不是空字符串。用 `match` 穷举，保证新增的 key 在编译期就必须提供两种语言的翻译。
- 宽度计算：中文字符占两列。ratatui 已经处理了这一点；但自己做截断或对齐时，要用 `unicode-width`（ratatui 已经依赖它，可以通过 `ratatui::text` 的 API 间接使用，不要再单独加依赖）。

### 7.6 其他

- 设置了 `NO_COLOR` 环境变量（任意值）时，不使用颜色，只用符号区分状态。
- Snapshot 加载时间超过 300ms 时（在真实的大仓库中测量），启动和刷新时先显示“加载中…”。复用 M4 的 `pending_job` 机制。
- 页眉显示库路径的缩写（`central_repo::skills_dir()`，把 home 替换为 `~`），方便用户确认当前用的是哪个库。

## 可选项（由维护者决定是否做；如果做，单独提交 commit）

### O1 启用和禁用（仅项目模式）`e`

- 在 `commands/projects.rs` 中，把 `toggle_project_skill` 这个 tauri command 的函数体提取为
  `pub fn toggle_project_skill_internal(store: &SkillStore, project_id: String, skill_relative_path: String, agent: String, enabled: bool) -> Result<(), AppError>`。
  tauri command 改为在 `spawn_blocking` 中调用它，**行为不变**。
- TUI 中：只有**正好选中一个 target**，并且当前格是 Deployed 时，`e` 才可用。按下后弹出 y/N 确认，再调用该函数。`relative_path` 从 snapshot 中取，这需要在 `DeployedCell` 中增加 `relative_path` 字段。
- 测试：启用、禁用来回切换后，副本在 `skills` 和 `skills-disabled` 之间移动，snapshot 中的 `enabled` 随之变化。

### O2 导入工作区独有的 skill `i`

- 在“仅在工作区（未入库）”区域中，`i` 对当前项执行导入：
  1. 调用 `commands::projects::plan_project_import(store, &record.id, &relative_path, &agent)`，并用 `project_import_refusal(&plan, false)` 判断是否需要覆盖。
  2. 预览弹窗显示操作类型（新建、相同内容或覆盖）。如果是覆盖，需要按 `F` 确认。
  3. 调用 `commands::projects::import_project_skill_to_center_internal(store, record.id, relative_path, agent, force)`。它内部会获取 RepoLock。
- 测试：导入后，库中出现该 skill，`project_only` 中不再有它，同一份副本变为 Deployed 且 `in_sync`。

## 测试

- 搜索和标签过滤的纯函数测试，包括两者组合生效的情况。
- 用 `TestBackend` 渲染详情弹窗，检查是否包含名称、库路径，以及每个 target 的状态。
- i18n 完整性测试（见 7.5）。
- 如果做了 O1 或 O2，加上对应的端到端测试。

## 验收标准

- [ ] 测试通过。
- [ ] 分别在 `--lang zh` 和 `--lang en` 下运行一遍完整流程，界面上没有另一种语言的文字残留（PR 中附截图）。
- [ ] 在 80×24 的终端中，所有弹窗都能完整显示或滚动查看，不会被截断。
