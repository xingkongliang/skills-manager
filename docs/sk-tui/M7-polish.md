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

## 可选项的状态

- O1 已做（单独一个 commit）：见下文“O1 的实现”。
- O2 已做（单独一个 commit）：见下文“O2 的实现”。

## 测试

- 搜索和标签过滤的纯函数测试，包括两者组合生效的情况。
- 用 `TestBackend` 渲染详情弹窗，检查是否包含名称、库路径，以及每个 target 的状态。
- i18n 完整性测试（见 7.5）。
- 如果做了 O1 或 O2，加上对应的端到端测试。

## 验收标准

- [x] 测试通过。
- [x] 分别在 `--lang zh` 和 `--lang en` 下运行一遍完整流程，界面上没有另一种语言的文字残留（PR 中附截图）。
- [x] 在 80×24 的终端中，所有弹窗都能完整显示或滚动查看，不会被截断。

### 实现时决定的事项（与上文有出入，供 review）

1. **`Key` 和 `ALL` 由同一个宏生成**（`i18n.rs` 的 `keys!`）：枚举和列表不可能不同步，测试遍历的 `ALL` 就是枚举本身。翻译仍由 `tr` 里穷举的 `match` 提供，少一种语言就编译不过。`ALL` 只在 `cfg(test)` 下存在。
2. **标签筛选的语义**（读了 `src/views/MySkills.tsx` 和 `src/components/TagFilterPills.tsx`，照搬）：
   - 多选标签是**任一**匹配：`skill.tags.some(t => tagFilters.has(t))`。
   - “无标签”是和标签并列的一个选项，与其他标签是**或**的关系（`matchUntagged || matchTag`）。
   - 它只在库中**确有无标签的 skill** 时才列出（桌面端的 `hasUntagged`：全部带标签时，这一项只会筛出空列表）。
   - 快照变化后，库里已经不存在的标签会被丢弃（`pruneStaleTagFilters`），否则列表会被一个看不见的筛选条件清空。
   - 标签的顺序与 store 一致（`get_all_tags` 的 `ORDER BY tag`）。
   - 搜索和标签同时生效，是“与”。
   - 标签列表是 snapshot 里出现过的全部标签，包括“仅在工作区”的 skill 的标签（O2 之后搜索和标签对两类行同样生效）。
3. **`/` 的编辑方式**。提示符从空串开始：新查询替换旧查询，空行时列表显示全部。之所以不预填旧查询，是因为提示符里只有 Backspace 可用（没有左右移动、没有 Home），预填的长查询改起来要按很多次 Backspace；而且 `Esc 清除过滤条件` 和“打开提示符什么都没改再按 Esc 把旧筛选清掉”在空串起点下是同一件事。输入即时生效，光标尽量停在原来的 skill 上，被筛掉时落在最后一行。提示符里 `Ctrl-C` 等同 `Esc`（退出输入并清除，不退出程序），`Ctrl-U` 清空当前行，`Enter` 保留（空查询 + Enter 即清除）。
4. **`skill_cursor` 是“通过筛选的行”的下标**（`App::list_rows`：先库中的 skill，再“仅在工作区”的 skill），没有筛选时就是全部，M3–M6 的按键测试只需要改一处（`G` 现在停在最后一行，也就是仅在工作区的 skill）。筛选只影响显示：被筛掉的 skill 上待执行的变更原样保留，页脚照常统计。
5. **页眉的库路径放在外框底边的右侧**（`Block::title_bottom`）。试过和同步方式一起右对齐放在标题行：80 列下中英文都要 48 列以上，会把 `(经由上级目录)` 挤掉，而“当前是哪个库”和“经由上级目录找到的工作区”都不能省。标题行保持 M3 的内容不变。
6. **加载中**。启动时 `App::new` 不再读快照：第一帧只画“加载中…”（外框加提示，不画空的面板），随后事件循环跑 `Job::Load`，和 M4 的 `pending_job` 是同一机制。读不到快照时照旧以错误退出，错误文本在终端恢复之后打印（`App::take_exit_error`）。刷新时只有**上一次**快照耗时 ≥ 300ms（`SLOW_SNAPSHOT`，`Instant` 测量）才先画“加载中…”并把重读作为 `Job::Reload`：快照很快的仓库按 `r` 不会闪一下弹窗，第一次遇到慢仓库的那一次刷新除外。
7. **`NO_COLOR`**：界面本来就不使用颜色，只有符号和 BOLD / DIM / REVERSED 三种属性，所以没有分支可加。新增测试 `no_frame_uses_colour`：渲染缓冲区里每个单元格的 fg / bg 都是 `Reset`。以后要加颜色，得先改这个测试，顺手就会处理 `NO_COLOR`。
8. **页脚按宽度和焦点取舍**：先列焦点所在栏最相关的键，再是通用键；放不下的按“最不有用的先丢”去掉，`? 帮助`、`q 退出` 和待执行的计数永远保留。英文页脚原本在 80 列下就会被截断（104 列，丢的是 `? help` 和 `q quit`），现在不会再截断。提示语新增 `Space 变更`、`/ 搜索`、`t 标签`、`Enter 部署  u 撤销  v 成员`。
9. **详情弹窗**：每个 target 一行，依次是 已部署/未部署、同步状态、link / copy / 外部链接 / 未知、禁用槽；有待执行的变更时最前面是 `待执行 +` 或 `待执行 −`，圆点仍是快照的状态。target 标签超过 40 列截断（`.agents/skills (Antigravity / Cline / Warp / …)`）。`SKILL.md` 的读取在 `skill_doc.rs`：这是 TUI 唯一一处自己打开文件的地方，只读；tab 展开为 4 列、去掉行尾空白；读不到时显示 `无法读取 SKILL.md` 和系统错误原文。来源一行是 `source_type` 加 `source_ref`。
10. **帮助**按“任意位置 / Targets 栏 / Skills 栏 / Presets 栏 / 计划预览和确认弹窗”分组，长行折行、续行缩进，80×24 下用 `↑↓ / PgUp PgDn` 滚动，末尾两段解释两种模式和 `.agents` 通用目录。滚动键新增 `g` / `G`（到顶 / 到底），所有可滚动的弹窗通用。
11. **预览里的两条英文改为结构化**：M4 的 preserved 提示原本是 backend 写死的英文句子（`BatchPreview.notes: Vec<String>`），zh 界面会残留英文；现在是 `Vec<Note>`，由 UI 用 `i18n` 措辞。`"unsynced"` 的兜底文案同理（`PreviewUnknownSync`）。
12. 验收脚本 `scripts/ci-verify-m7.sh`（做法同 M4–M6 的脚本，一次性）。

### O1 的实现（2026-12-09）

- `commands/projects.rs`：`toggle_project_skill` 的函数体原样提取为 `pub fn toggle_project_skill_internal(store, project_id, skill_relative_path, agent, enabled)`，tauri command 改为在 `spawn_blocking` 里调用它。错误文案逐字未变。lib 新增测试 `project_plan_tests::toggle_project_skill_internal_moves_the_copy_between_the_slots_and_back`：部署后禁用、启用，副本在两个槽之间来回，扫描结果里的 `enabled` 随之变化；不安全的相对路径在动任何东西之前被拒绝。
- 模型：`DeployedCell.relative_path: Option<String>`（项目模式有值，全局模式为 `None`）。
- `Backend::set_skill_enabled(&EnableRequest) -> Result<(), String>`：项目模式调用上面那个函数，错误文本原样返回给状态栏；全局模式不可达（`App` 先拒绝）。
- `e`（仅 Skills 栏）：不是项目模式、选中的 target 不是正好一个、或当前 skill 在所选 target 上没有已部署的副本，都在到 backend 之前拒绝，状态栏说明原因。满足条件时弹出 y/N（标题“启用/禁用”，正文“禁用 alpha（.claude/skills）？y/N”），`y` 之后进入“执行中”，走 `pending_job` 机制（`Job::ToggleEnabled`）；完成后重新读快照，状态栏显示“已禁用 alpha”或“已启用 alpha”。在禁用槽里的副本，`e` 就是启用。
- 测试（sk-tui）：`app::o1_tests` 覆盖上述守卫、两种语言下的提问、`n` 关闭不写、`y` 排队并执行；`backend::project::tests::e_moves_a_copy_to_the_disabled_slot_and_back` 用真实 backend 走完整流程：`.test/skills/demo` → `.test/skills-disabled/demo` → 回来，snapshot 的 `enabled` 为 false → true。验收脚本的 E 节在真终端里重复这一流程，并用 CLI `projects show` 确认两边一致。

### O2 的实现（2026-12-09）

- 光标现在是整张列表的光标：库中的行之后是“仅在工作区（未入库）”的标题行，再是仅在工作区的行；标题只是排版上的一行，光标不会停在它上面（`j`/`k`/`G` 跨过它）。搜索和标签筛选对这些行同样生效（名称、描述、标签），标签弹窗也列出它们的标签。在仅在工作区的行上，`Space` 和 `Enter` 不部署、不弹详情，状态栏提示按 `i`。
- `i`（光标在仅在工作区的行上）：`Backend::plan_import` 调用 `commands::projects::plan_project_import(store, &record.id, &relative_path, &agent)`，再用 `project_import_refusal(&plan, false)` 判断是否需要覆盖；弹窗显示操作类型（新建 / 相同内容 / 覆盖），覆盖时连同库的拒绝理由一起显示。`Enter` 执行（`Job::Import`，`force = false`）；需要覆盖时 `Enter` 只在状态栏说明“按 F 确认覆盖”，`F` 才以 `force = true` 执行；`Esc` 返回。执行调用 `commands::projects::import_project_skill_to_center_internal(store, record.id, relative_path, agent, force)`，它自己取 RepoLock。完成后重新读快照，状态栏显示“已导入 {name}：{库路径}”。`relative_path` 和 `agent`（目录组的 key）从 snapshot 的 `ProjectOnlyRow` 取。
- `ProjectOnlyRow` 多了 `description` 和 `tags`（来自扫描结果），模型里 `relative_path` 原本就有。
- 测试：`app::o2_tests` 覆盖光标跨过标题、`Space`/`Enter` 的提示、`i` 的预览与 `Enter`、覆盖需要 `F`、`Esc`、搜索定位到仅在工作区的 skill；`filter::tests` 覆盖对两类行的筛选和标签列表。`backend::project::tests::i_imports_a_workspace_only_skill_into_the_library` 用真实 backend 走完整流程：库中出现该 skill（在隔离的库目录下，通过 `central_repo::set_runtime_base_dir_override`，测试之间用一把静态锁串行）、审计里有 `import`、`project_only` 里不再有它、同一份副本变为 Deployed 且 `in_sync`；另有覆盖需要 `force`、以及库拒绝计划的文案原样返回两条。验收脚本的 I 节在真终端里重复这一流程，并用 CLI `skills list` 确认。

### 验收记录（2026-12-09，M7 实现）

与 M4–M6 一样在功能分支上开发（三个 commit：必做项、O1、O2），尚未提 PR。真终端的验收项用 `scripts/ci-verify-m7.sh` 在 pty 里执行（160×34 与 80×24 两种，`RESULT: M7 acceptance PASS`，帧转储在 `/tmp/sk-tui-m7.*/`）。全程使用隔离的 HOME。

- 测试：`cargo test --bin sk-tui` 210 个全过（M6 时 137 个）：必做项新增 49 个（`filter::tests` 8 个覆盖搜索、标签的任一/无标签语义、两者组合、过期标签的清理（O2 又加 1 个）；`skill_doc::tests`；`i18n::tests::every_key_is_translated_in_both_languages`；`app::m7_tests` 覆盖 `/` 的即时过滤、Enter/Esc/Ctrl-C/Ctrl-U、光标跟随、筛选不影响待执行项、`t` 的多选/应用/取消、与搜索组合、`Enter` 详情、首帧加载、启动失败、慢快照的刷新、帮助滚动；`ui::*` 的渲染测试覆盖标题计数、无匹配提示、页脚取舍、详情弹窗在两种语言和 80×24 下的显示、帮助分组与滚动、标签弹窗、页眉底边的库路径、无颜色断言）。O1 新增 9 个，O2 新增 15 个（见上文两节）。lib：`project_plan_tests` 28 个全过（新增 1 个），整体 713 过、7 忽略、2 失败——失败的两条都在 `core::cli_bridge::tests`，是 root 用户下的权限语义，其中 `publishing_stamps_only_after_the_copy_runs` 只在整包并行跑时失败、单独跑通过；在未改动的工作树上同样如此（M6 记录的是其中一条）。CLI 25 个全过。
- clippy（`cargo clippy --bin sk-tui --tests`，rustc 1.100）：`src/bin/sk-tui/` 和 `commands/projects.rs` 中本次新增的代码零告警；M6 及之前的 4 处在新工具链下有告警（`ui/preview.rs:176`、`ui/targets.rs:122`、`ui/mod.rs:499`、`backend/project.rs` 测试里的 `clone`），未动。rustfmt：`src/bin/sk-tui/` 全部干净（`Modal` 枚举里几个既有的变体因枚举变大被 rustfmt 折成一行，属于同一处改动的格式化结果）；`commands/projects.rs` 只让新增代码符合 rustfmt，没有格式化既有代码。
- `grep -rn "fs::remove\|fs::write\|create_dir" src-tauri/src/bin/sk-tui`：测试代码之外为空。TUI 自己读取的文件只有 `SKILL.md`（`skill_doc.rs`）。
- 静态检查脚本 A 节的两条规则都通过。
- 真终端（`ci-verify-m7.sh`）：
  - L/H：第一帧只有外框、底边的 `library: ~/.skills-manager/skills` 和“Loading…”提示，没有任何面板；下一帧才是完整界面。
  - S：`/` 后键入 `pd`，标题变为 `Skills  1/3  filter: pd`，列表只剩 alpha，页脚是 `filter: pd   Enter keep   Esc clear   Ctrl-U wipe`；Enter 保留，再按 `/` 时空行让全部行回来，Esc 清除。
  - T：`t` 弹窗列出 docs、rust、untagged；Esc 取消不生效；选 docs 和 untagged 后 Enter，标题 `Skills  2/3  tags: docs, untagged`；再搜索 `xp` 后 `Skills  1/3  filter: xp  tags: docs, untagged`，只剩 gamma。
  - D：alpha 的详情：描述、标签、来源（含 `source_ref`）、库路径、每个 target 的状态（`.claude/skills  (Claude Code)  deployed  in sync  link`，其余 not deployed，`.agents/skills (Antigravity / Cline / …` 截断），`first 40 lines of SKILL.md` 到 `line 32`（fixture 的前 8 行是 front matter），没有 `line 33`。
  - ?：帮助的五个分组、两种模式和 `.agents` 的两段说明都在；`G` 到底后末尾完整。
  - N（80×24）：详情、帮助、标签弹窗、搜索提示都完整或可滚动到末尾，帧转储中没有任何一行超过 80 列。
  - Z：`--lang zh` 下把详情、帮助、标签、搜索各打开一遍，压缩后的屏幕文本里没有任何界面英文（`Anywhere`、`Skill details`、`Filter by tag`、`Loading`、`filter:` 等都不出现）；`--lang en` 下同样的按键没有任何中文。
  - E（O1）：只选 `.claude/skills`，Skills 栏按 `e` 弹出 `Disable alpha on .claude/skills? y/N`，`n` 关闭；`e`、`y` 后状态栏 `alpha disabled`，`.claude/skills/alpha` 移到了 `.claude/skills-disabled/alpha`；`e`、`y` 再回到原处，状态栏 `alpha enabled`。最后再禁用一次，CLI `projects show` 列出的是 `skills-disabled/alpha`，与 TUI 一致。
  - I（O2）：`G` 到 `local-only` 行，`i` 弹出 `Import local-only into the library (from .claude/skills)` 和 `Creates this skill in the library.`；Enter 后状态栏 `Imported local-only: <HOME>/.skills-manager/skills/local-only`，`skills list` 里有它。再启动一次：Skills 栏 `Skills  4`，“仅在工作区”区块消失，`local-only ●`，详情里 `.claude/skills (Claude Code)  deployed  in sync  copy`。
