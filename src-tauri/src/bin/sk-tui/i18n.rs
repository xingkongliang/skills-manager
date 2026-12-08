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
    HelpTitle,
    HelpClose,
    HelpRowTab,
    HelpRowMove,
    HelpRowPage,
    HelpRowJump,
    HelpRowSpace,
    HelpRowOnlyThis,
    HelpRowRefresh,
    HelpRowHelp,
    HelpRowQuit,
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
        Key::HelpTitle => ("按键", "Keys"),
        Key::HelpClose => ("Esc / q 关闭", "Esc / q to close"),
        Key::HelpRowTab => (
            "Tab / Shift-Tab   在 Targets 和 Skills 之间切换焦点",
            "Tab / Shift-Tab   switch focus between Targets and Skills",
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
        Key::HelpRowRefresh => ("r                 重新加载", "r                 reload"),
        Key::HelpRowHelp => ("?                 打开或关闭本帮助", "?                 open or close this help"),
        Key::HelpRowQuit => ("q / Ctrl-C        退出", "q / Ctrl-C        quit"),
    };
    match lang {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
