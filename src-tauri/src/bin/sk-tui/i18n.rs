//! zh / en strings for sk-tui. Only what the launch-context stage needs; later
//! milestones extend `Key`. No third-party i18n crate: one `match` is enough.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Zh,
    En,
}

/// `--lang` beats the desktop app's `language` setting, which beats `LANG`.
/// Anything starting with `zh` is Chinese; everything else is English.
pub fn detect_lang(flag: Option<&str>, app_setting: Option<&str>, env_lang: Option<&str>) -> Lang {
    let chosen = flag.or(app_setting).or(env_lang).unwrap_or("");
    if chosen.trim().to_ascii_lowercase().starts_with("zh") {
        Lang::Zh
    } else {
        Lang::En
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    NotAWorkspaceYet,
    RegisterCreatesDirs,
    RegisterShowsInDesktop,
    RegisterThisDir,
    RegisterGitRoot,
    Quit,
    UnknownChoice,
    RefuseNotADirectory,
    RefuseContainsHome,
    RefuseForbidden,
    UseGlobalHint,
    TerminalTooSmall,
    HeaderGlobal,
    HeaderProject,
    HeaderViaAncestor,
    HeaderSyncMode,
    SyncSymlink,
    SyncCopy,
    PaneTargets,
    PaneSkills,
    TargetsSelected,
    NotInstalled,
    Disabled,
    SelectTargetsHint,
    ProjectOnlyHeading,
    StatusDiverged,
    StatusProjectNewer,
    StatusCenterNewer,
    HintTab,
    HintMove,
    HintToggleTarget,
    HintOnlyThis,
    HintRefresh,
    HintHelp,
    HintQuit,
    StatusReloaded,
    StatusTargetNotInstalled,
    StatusTargetDisabled,
    StatusChangesetCleared,
    StatusNothingToExecute,
    StatusPreviewBlocked,
    ConfirmQuit,
    ConfirmQuitTitle,
    ResultTitle,
    ResultDone,
    ResultPreserved,
    ResultClose,
    PreviewTitle,
    PreviewBlocked,
    PreviewSkipBlocked,
    PreviewEnter,
    PreviewEsc,
    PreviewAlready,
    PreviewNotDeployed,
    PreviewConflict,
    PreviewScroll,
    ForceTitle,
    ForceWarning,
    ForceDelete,
    ForceSkip,
    ForceCancel,
    WorkingTitle,
    WorkingText,
    PendingLabel,
    PendingElsewhere,
    HelpTitle,
    HelpClose,
    HelpRowTab,
    HelpRowMove,
    HelpRowPage,
    HelpRowJump,
    HelpRowSpace,
    HelpRowOnlyThis,
    HelpRowSpaceSkill,
    HelpRowApply,
    HelpRowClear,
    HelpRowRefresh,
    HelpRowHelp,
    HelpRowQuit,
    HintApply,
    HintClear,
    PanePresets,
    PresetSkillCount,
    PresetCoverage,
    StatusNoPresets,
    HintPresets,
    StatusPresetNeedsEmptyChangeset,
    StatusPresetEmpty,
    StatusPresetNoAgents,
    PreviewDeployPreset,
    PreviewUndeployPreset,
    PresetPickerTitle,
    PresetPickerKeys,
    PresetMembersTitle,
    PresetMemberMissing,
    ForceSkipTargets,
    HelpRowPresets,
    HelpRowPresetDeploy,
    HelpRowPresetUndeploy,
    HelpRowPresetMembers,
    UniversalTitle,
    UniversalUndetected,
    UniversalAlsoReadBy,
    UniversalNeedsOwner,
    UniversalOr,
    PreviewUniversalLinks,
    PreviewDuplicate,
    PreviewDedupe,
    HelpRowDedupe,
}

pub fn tr(lang: Lang, key: Key) -> &'static str {
    let (zh, en) = match key {
        Key::NotAWorkspaceYet => (
            "当前目录还不是 skills-manager 的工作区：",
            "This directory is not a skills-manager workspace yet:",
        ),
        Key::RegisterCreatesDirs => (
            "注册后会在工作区中创建 .claude/skills 和 .claude/skills-disabled（与桌面端一致），",
            "Registering creates .claude/skills and .claude/skills-disabled in the workspace (same as the desktop app),",
        ),
        Key::RegisterShowsInDesktop => (
            "并出现在桌面端的项目列表中。",
            "and adds it to the desktop app's project list.",
        ),
        Key::RegisterThisDir => ("注册", "Register"),
        Key::RegisterGitRoot => ("注册 git 仓库根目录", "Register the git repository root"),
        Key::Quit => ("退出", "Quit"),
        Key::UnknownChoice => ("请输入 1、2 或 q。", "Enter 1, 2 or q."),
        Key::RefuseNotADirectory => (
            "启动目录不存在或不是目录：",
            "The start directory does not exist or is not a directory:",
        ),
        Key::RefuseContainsHome => (
            "启动目录是主目录的上级目录，不能作为工作区：",
            "The start directory contains the home directory and cannot be a workspace:",
        ),
        Key::RefuseForbidden => (
            "启动目录位于 skills-manager 管理的目录之内，不能作为工作区：",
            "The start directory is inside a directory skills-manager manages and cannot be a workspace:",
        ),
        Key::UseGlobalHint => (
            "要配置全局 skill，请使用 --global，或在主目录中运行 sk-tui。",
            "To configure global skills, use --global, or run sk-tui from your home directory.",
        ),
        Key::TerminalTooSmall => ("终端太小", "Terminal too small"),
        Key::HeaderGlobal => ("全局", "global"),
        Key::HeaderProject => ("工作区", "workspace"),
        Key::HeaderViaAncestor => ("(经由上级目录)", "(via an ancestor directory)"),
        Key::HeaderSyncMode => ("同步方式", "sync mode"),
        Key::SyncSymlink => ("symlink", "symlink"),
        Key::SyncCopy => ("copy", "copy"),
        Key::PaneTargets => ("Targets", "Targets"),
        Key::PaneSkills => ("Skills", "Skills"),
        Key::TargetsSelected => ("已选", "selected"),
        Key::NotInstalled => ("未安装", "not installed"),
        Key::Disabled => ("已禁用", "disabled"),
        Key::SelectTargetsHint => (
            "在左侧用 Space 选择要配置的 target",
            "Pick the targets to configure on the left with Space",
        ),
        Key::ProjectOnlyHeading => (
            "仅在工作区（未入库）",
            "Workspace only (not in the library)",
        ),
        Key::StatusDiverged => ("≠分歧", "≠ diverged"),
        Key::StatusProjectNewer => ("↑项目更新", "↑ project newer"),
        Key::StatusCenterNewer => ("↓库更新", "↓ library newer"),
        Key::HintTab => ("Tab 切换", "Tab switch pane"),
        Key::HintMove => ("↑↓ 移动", "↑↓ move"),
        Key::HintToggleTarget => ("Space 选择 target", "Space toggle target"),
        Key::HintOnlyThis => ("x 只选当前", "x only this target"),
        Key::HintRefresh => ("r 刷新", "r refresh"),
        Key::HintHelp => ("? 帮助", "? help"),
        Key::HintQuit => ("q 退出", "q quit"),
        Key::StatusReloaded => ("已重新加载", "Reloaded"),
        Key::StatusTargetNotInstalled => (
            "该 target 未安装，无法选择",
            "That target is not installed and cannot be selected",
        ),
        Key::StatusTargetDisabled => (
            "该 target 已禁用，无法选择",
            "That target is disabled and cannot be selected",
        ),
        Key::StatusChangesetCleared => ("已清空待执行的变更", "Pending changes cleared"),
        Key::StatusNothingToExecute => ("没有可执行的变更", "Nothing to execute"),
        Key::StatusPreviewBlocked => (
            "有冲突，无法执行。按 s 跳过有冲突的 target，或按 Esc 返回。",
            "There are conflicts, so nothing can run. Press s to skip the blocked targets, or Esc to go back.",
        ),
        Key::ConfirmQuit => ("有未执行的变更，确定退出？y/N", "Changes are pending — quit anyway? y/N"),
        Key::ConfirmQuitTitle => ("退出", "Quit"),
        Key::ResultTitle => ("执行结果", "Result"),
        Key::ResultDone => ("已完成", "Done"),
        Key::ResultPreserved => (
            "以下路径与部署记录不一致，已保留：",
            "These paths no longer match the recorded deployment and were preserved:",
        ),
        Key::ResultClose => ("Enter / Esc 关闭", "Enter / Esc to close"),
        Key::PreviewTitle => ("计划预览", "Plan preview"),
        Key::PreviewBlocked => ("个 target 有冲突，无法执行。", "target(s) have conflicts and cannot run."),
        Key::PreviewSkipBlocked => ("s 跳过有冲突的 target", "s skip the blocked targets"),
        Key::PreviewEnter => ("Enter 执行", "Enter execute"),
        Key::PreviewEsc => ("Esc 返回", "Esc back"),
        Key::PreviewAlready => ("已存在", "already there"),
        Key::PreviewNotDeployed => ("未部署", "not deployed"),
        Key::PreviewConflict => ("冲突", "conflict"),
        Key::PreviewScroll => ("↑↓ / PgUp PgDn 滚动", "↑↓ / PgUp PgDn scroll"),
        Key::ForceTitle => ("确认删除", "Confirm removal"),
        Key::ForceWarning => (
            "这些副本含有库中没有的内容，删除后无法恢复。",
            "These copies hold content the library does not have; deleting them cannot be undone.",
        ),
        Key::ForceDelete => ("F 强制删除", "F force delete"),
        Key::ForceSkip => ("s 跳过这些 skill", "s skip these skills"),
        Key::ForceCancel => ("Esc 取消", "Esc cancel"),
        Key::WorkingTitle => ("执行中", "Working"),
        Key::WorkingText => ("执行中…", "Working…"),
        Key::PendingLabel => ("待执行", "pending"),
        Key::PendingElsewhere => ("项在未选中的 target 上", "item(s) on unselected targets"),
        Key::HelpTitle => ("按键", "Keys"),
        Key::HelpClose => ("Esc / q 关闭", "Esc / q to close"),
        Key::HelpRowTab => (
            "Tab / Shift-Tab   在 Targets、Skills 和 Presets 之间切换焦点",
            "Tab / Shift-Tab   switch focus between Targets, Skills and Presets",
        ),
        Key::HelpRowMove => ("↑ ↓ / k j         移动", "↑ ↓ / k j         move"),
        Key::HelpRowPage => ("PgUp / PgDn       翻页", "PgUp / PgDn       page"),
        Key::HelpRowJump => ("g / G             到顶 / 到底", "g / G             jump to top / bottom"),
        Key::HelpRowSpace => (
            "Space（Targets）  选中或取消当前 target",
            "Space (Targets)   select or deselect the current target",
        ),
        Key::HelpRowOnlyThis => (
            "x（Targets）      只选中当前 target",
            "x (Targets)       select only the current target",
        ),
        Key::HelpRowSpaceSkill => (
            "Space（Skills）   把当前 skill 加入或移出变更集",
            "Space (Skills)    add or remove the current skill from the changeset",
        ),
        Key::HelpRowApply => ("a                 预览变更集，确认后执行", "a                 preview the changeset, then execute"),
        Key::HelpRowClear => ("c                 清空变更集", "c                 clear the changeset"),
        Key::HelpRowRefresh => ("r                 重新加载", "r                 reload"),
        Key::HelpRowHelp => ("?                 打开或关闭本帮助", "?                 open or close this help"),
        Key::HelpRowQuit => ("q / Ctrl-C        退出", "q / Ctrl-C        quit"),
        Key::HintApply => ("a 预览并执行", "a preview and execute"),
        Key::HintClear => ("c 清空变更", "c clear changes"),
        Key::PanePresets => ("Presets", "Presets"),
        // `{n}` is the number of skills.
        Key::PresetSkillCount => ("{n} 个 skill", "{n} skill(s)"),
        // `{deployed}/{total}`: skills of the preset, and how many of them
        // every selected target already has.
        Key::PresetCoverage => ("所选 targets：{deployed}/{total}", "selected targets: {deployed}/{total}"),
        Key::StatusNoPresets => ("没有 preset", "There are no presets"),
        Key::HintPresets => ("p Presets", "p Presets"),
        Key::StatusPresetNeedsEmptyChangeset => (
            "请先执行（a）或清空（c）待执行的变更",
            "Apply (a) or clear (c) the pending changes first",
        ),
        Key::StatusPresetEmpty => ("preset 为空", "The preset has no skills"),
        Key::StatusPresetNoAgents => (
            "所选 targets 没有可用的 agent",
            "No selected target has an agent to deploy to",
        ),
        // `{name}` is the preset, `{count}` the number of targets.
        Key::PreviewDeployPreset => (
            "部署 Preset「{name}」到 {count} 个 target",
            "Deploy preset \"{name}\" to {count} target(s)",
        ),
        Key::PreviewUndeployPreset => (
            "从 {count} 个 target 撤销 Preset「{name}」",
            "Undeploy preset \"{name}\" from {count} target(s)",
        ),
        Key::PresetPickerTitle => ("Presets", "Presets"),
        Key::PresetPickerKeys => (
            "Enter / d 部署   u 撤销   v 成员   Esc 关闭   ↑↓ 移动",
            "Enter / d deploy   u undeploy   v members   Esc close   ↑↓ move",
        ),
        Key::PresetMembersTitle => ("Preset「{name}」  {n} 个 skill", "Preset \"{name}\"  {n} skill(s)"),
        Key::PresetMemberMissing => ("不在库中", "not in the library"),
        Key::ForceSkipTargets => ("s 跳过这些 target", "s skip these targets"),
        Key::HelpRowPresets => (
            "p                 焦点切到 Presets 栏（终端较矮时改为打开列表弹窗）",
            "p                 focus the Presets pane (opens its list as a popup on a short terminal)",
        ),
        Key::HelpRowPresetDeploy => (
            "d（Presets）      把当前 preset 部署到所选 targets，先预览（Enter 相同）",
            "d (Presets)       deploy the current preset to the selected targets, preview first (Enter too)",
        ),
        Key::HelpRowPresetUndeploy => (
            "u（Presets）      从所选 targets 撤销当前 preset，先预览",
            "u (Presets)       undeploy the current preset from the selected targets, preview first",
        ),
        Key::HelpRowPresetMembers => (
            "v（Presets）      查看当前 preset 的成员",
            "v (Presets)       show the members of the current preset",
        ),
        // `{dir}` is the directory label.
        Key::UniversalTitle => ("★ {dir}（通用）", "★ {dir} (universal)"),
        Key::UniversalUndetected => (
            "未检测到读取方 agent，仍可部署",
            "No reader agent detected; deploying still works",
        ),
        // `{names}` are the extra readers, joined with ` / `.
        Key::UniversalAlsoReadBy => ("也会读取：{names}", "also read by: {names}"),
        // `{agents}` are the owners of the global directory, joined with `or`.
        Key::UniversalNeedsOwner => (
            "全局 ~/.agents/skills 需要 {agents} 已安装并启用",
            "The global ~/.agents/skills needs {agents} installed and enabled",
        ),
        Key::UniversalOr => ("或", "or"),
        Key::PreviewUniversalLinks => (
            "Antigravity 不加载指向工作区外的链接（#653）。现在没有检测到可用的 Antigravity，所以按设置写入链接。如果以后要在 Antigravity 中使用这些 skill，需要移除后重新部署（届时会自动改为复制）。",
            "Antigravity does not load links that point outside the workspace (#653). No usable Antigravity is detected now, so links are written as configured. To use these skills in Antigravity later, remove and redeploy them (they will then be copied).",
        ),
        // `{agent}` the reader, `{skill}` the skill, `{own}` its own directory,
        // `{universal}` `~/.agents/skills`.
        Key::PreviewDuplicate => (
            "{agent} 会同时从 {own} 和 {universal} 加载 {skill}。",
            "{agent} will load {skill} from both {own} and {universal}.",
        ),
        Key::PreviewDedupe => ("D 去掉重复副本", "D drop duplicate copies"),
        Key::HelpRowDedupe => (
            "D（预览）         去掉 agent 自己目录中与通用目录重复的 skill",
            "D (preview)       drop the skills an agent would load from both its own directory and ~/.agents/skills",
        ),
    };
    match lang {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

/// `tr` with `{name}` placeholders filled in. Only the few strings that
/// carry a value; everything else stays a `&'static str`.
pub fn trf(lang: Lang, key: Key, values: &[(&str, &str)]) -> String {
    let mut text = tr(lang, key).to_string();
    for (name, value) in values {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trf_fills_every_placeholder() {
        assert_eq!(
            trf(
                Lang::En,
                Key::PresetCoverage,
                &[("deployed", "8"), ("total", "12")]
            ),
            "selected targets: 8/12"
        );
        assert_eq!(
            trf(
                Lang::Zh,
                Key::PreviewDeployPreset,
                &[("name", "Web"), ("count", "2")]
            ),
            "部署 Preset「Web」到 2 个 target"
        );
    }

    #[test]
    fn detect_lang_prefers_the_flag_then_the_setting_then_the_environment() {
        assert_eq!(detect_lang(Some("zh"), Some("en"), Some("en")), Lang::Zh);
        assert_eq!(detect_lang(Some("en"), Some("zh"), Some("zh")), Lang::En);
        assert_eq!(detect_lang(None, Some("zh"), Some("en")), Lang::Zh);
        assert_eq!(detect_lang(None, None, Some("zh")), Lang::Zh);
        assert_eq!(detect_lang(None, None, None), Lang::En);
    }

    #[test]
    fn detect_lang_reads_every_zh_spelling_as_chinese_and_the_rest_as_english() {
        assert_eq!(detect_lang(Some("zh-TW"), None, None), Lang::Zh);
        assert_eq!(detect_lang(Some("zh_CN.UTF-8"), None, None), Lang::Zh);
        assert_eq!(detect_lang(Some("es"), None, None), Lang::En);
        assert_eq!(detect_lang(Some("ko"), None, None), Lang::En);
        assert_eq!(detect_lang(None, None, Some("en_US.UTF-8")), Lang::En);
    }
}
