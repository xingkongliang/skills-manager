# M9 发布与文档

**PR**：PR-E（与 M8 一起提交）　**前置**：M8　**REVIEW 深度**：Deep（改动 release workflow 和发布资产）

## 目标

按决策 D4，sk-tui 的发布方式与 CLI 完全一致：

1. **随桌面安装包发布**：sk-tui 位于 `src-tauri/src/bin/`，Tauri 打包时会自动带上它，不需要配置。本阶段在 release 构建中**加一道检查**，确保它确实在安装包里。
2. **独立资产**：每次 release 都发布 `sk-tui-<平台>`，与 CLI 资产并列。macOS 版本要签名并公证。
3. 完善 npm 脚本和中英文 README，准备好 CHANGELOG 文案。

## 1. `.github/workflows/release.yml`

只在 CLI 对应的步骤中加入 sk-tui，**不改动 Tauri 构建步骤**。

### 1.1 构建：扩展现有的 “Build CLI binary”

```yaml
      - name: Build CLI and sk-tui binaries
        run: >-
          cargo build --release
          --manifest-path src-tauri/Cargo.toml
          --bin skills-manager-cli
          --bin sk-tui
          --target ${{ matrix.target }}
```

“Build with Tauri” 步骤本身会构建并打包包内所有的二进制。上面这一步构建出的是独立资产所用的那份二进制，路径与 CLI 一样，在 `src-tauri/target/<target>/release/` 下。

### 1.2 检查安装包中有 sk-tui（新增，放在 “Build with Tauri” 之后）

```yaml
      - name: Check sk-tui ships in the desktop bundle
        shell: bash
        run: |
          set -euo pipefail
          case "${{ matrix.platform }}" in
            ubuntu-*)
              DEB=$(find src-tauri/target/${{ matrix.target }}/release/bundle/deb -name '*.deb' | head -1)
              dpkg -c "$DEB" | grep -q 'usr/bin/sk-tui$' || { echo "sk-tui missing from $DEB" >&2; exit 1; }
              ;;
            macos-*)
              APP=$(find src-tauri/target/${{ matrix.target }}/release/bundle/macos -maxdepth 1 -name '*.app' | head -1)
              test -x "$APP/Contents/MacOS/sk-tui" || { echo "sk-tui missing from $APP" >&2; exit 1; }
              ;;
            *) echo "Windows installer contents are not inspected here; see M0 findings Q1" ;;
          esac
```

> 先在 M0 的 findings（Q1）中核对 deb 包内的实际路径，以及 `.app` 的实际位置，再据此调整这里的 grep 和 find 条件。

**macOS 安装包的签名**：`.app` 中已经有一个附带的 CLI，而且桌面端的公证一直能通过，说明 tauri-action 会为 `Contents/MacOS/` 下的附带二进制签名。sk-tui 也走同一条路径。验收时检查 “Build with Tauri” 步骤中公证的结果仍是 Accepted。

### 1.3 独立资产的 macOS 签名和公证

在现有的 “Sign and notarize macOS CLI binary” 步骤中，把“签名 → 校验 → 压缩 → notarytool 提交 → 检查是否 Accepted”这一段改为对两个二进制循环执行。这样可以复用同一个 keychain 和 `trap` 清理逻辑：

```bash
for BIN in skills-manager-cli sk-tui; do
  BIN_PATH="src-tauri/target/${{ matrix.target }}/release/$BIN"
  codesign --force --options runtime --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$BIN_PATH"
  # …原有的 codesign --verify、Authority 检查、runtime 标志检查，把 $CLI_PATH 换成 $BIN_PATH…
  ARCHIVE="$RUNNER_TEMP/$BIN-${{ matrix.label }}.zip"
  ditto -c -k --keepParent "$BIN_PATH" "$ARCHIVE"
  # …原有的 notarytool submit 和 jq 检查 Accepted…
done
```

- 步骤名改为 “Sign and notarize macOS CLI and sk-tui binaries”。
- 错误信息中的 “CLI” 改为 `$BIN`，这样出错时能看出是哪个二进制。

### 1.4 上传：扩展现有的 “Upload CLI binary to draft release”

把上传逻辑改为对两个二进制循环执行，资产命名规则与 CLI 相同：

```bash
set -euo pipefail
for BIN in skills-manager-cli sk-tui; do
  if [[ "${{ matrix.platform }}" == "windows-latest" ]]; then
    SRC="src-tauri/target/${{ matrix.target }}/release/$BIN.exe"
    ASSET="$BIN-${{ matrix.label }}.exe"
  else
    SRC="src-tauri/target/${{ matrix.target }}/release/$BIN"
    ASSET="$BIN-${{ matrix.label }}"
  fi
  cp "$SRC" "$RUNNER_TEMP/$ASSET"
  gh release upload "${{ github.ref_name }}" --repo "${{ github.repository }}" "$RUNNER_TEMP/$ASSET" --clobber
done
```

步骤名改为 “Upload CLI and sk-tui binaries to draft release”。CLI 的资产名**必须保持不变**，Homebrew 和 Scoop 都按名称取资产，见 REVIEW.md。

### 1.5 校验资产

在 `verify-updater-assets` job 中，在 CLI 资产的检查列表里加入以下资产。平台与 CLI 检查的平台集合相同：

```text
sk-tui-macOS-arm64
sk-tui-macOS-x64
sk-tui-Windows-x64.exe
sk-tui-Linux-x64
```

错误信息中的 `Missing CLI release asset` 改为 `Missing release asset`，或者按资产前缀分别提示。

### 1.6 Release 说明

在 “Extract changelog” 步骤生成的 body 中，如果有“下载说明”这类段落，就加一行 sk-tui 的说明；没有的话就不加。**不要**为此改动 body 的整体结构。

## 2. 本地脚本

扩展 `scripts/run-rust-cli.mjs`。写法与现有的 `cli`、`build`、`install` 一样，只是把 `--bin skills-manager-cli` 换成 `--bin sk-tui`：

| mode | cargo 参数 |
|---|---|
| `tui` | `run --quiet --manifest-path src-tauri/Cargo.toml --bin sk-tui -- …extraArgs` |
| `tui:build` | `build --manifest-path src-tauri/Cargo.toml --bin sk-tui` |
| `tui:install` | `install --path src-tauri --bin sk-tui --locked --force` |

在 `package.json` 中加入：

```json
"tui": "node scripts/run-rust-cli.mjs tui",
"tui:build": "node scripts/run-rust-cli.mjs tui:build",
"tui:install": "node scripts/run-rust-cli.mjs tui:install"
```

## 3. 文档

### README.md 和 README.zh-CN.md

在 CLI 一节之后，新增同级的一节 “Terminal UI (sk-tui)” / “终端界面（sk-tui）”，两种语言的内容要对应。包括：

1. **简介**（一句话）：在任意目录运行 `sk-tui`，为该工作区配置 skill；在主目录运行，则配置全局 skill。
2. **安装**：
   - **随桌面端安装（推荐）**：桌面端每次启动时，都会把 sk-tui 和 CLI 一起发布到 `~/.skills-manager/bin/`（M8）。把这个目录加入 PATH 后，所有平台上都能直接运行 `sk-tui`：
     - macOS / Linux：`export PATH="$HOME/.skills-manager/bin:$PATH"`
     - Windows：把 `%USERPROFILE%\.skills-manager\bin` 加到用户环境变量 PATH 中
     - 安装或升级桌面端之后，要先打开一次桌面端，这份副本才会出现或更新。如果 sk-tui 提示“没有完整发布”，也是打开一次桌面端就能解决。
     - Linux 的 `.deb` / `.rpm` 还会把 sk-tui 装到 `/usr/bin/sk-tui`，不加 PATH 也能用。
   - **不安装桌面端**（服务器、WSL）：下载 release 资产 `sk-tui-<平台>`，命令写法沿用 README 中 CLI 那一段（`curl -L -o ~/.local/bin/sk-tui …`、`chmod +x`）。
   - **从源码安装**：`npm run tui:install`。
   - 在 README 现有的 “Where the binary lives” 一节中，补充说明 `bin/` 目录里现在有两个二进制，以及 `.sk-tui.version` 这个 stamp 的作用。
3. **使用**：
   - `cd your-repo && sk-tui`：首次运行会询问是否注册，并说明会创建 `.claude/skills` 和 `.claude/skills-disabled`。
   - `cd ~ && sk-tui`，或者 `sk-tui --global`。
   - 常用按键：Space、`a`、`p`、`/`、`?`、`q`。
4. **`.agents/skills`**：配置一次，Antigravity、Cline、Warp、GitLab Duo 都会读取。在项目中，即使这些 agent 都没有检测到也可以部署；在全局模式下，需要 Cline 或 Warp 已安装。
5. **安全**：所有写入都会先预览；删除含有库中没有的内容的副本时，需要再次确认；复制还是链接，跟随设置中的“同步方式”。
6. **与桌面端同时使用**：引用 README 中 “Concurrent use with the desktop app” 一节的说明。

### CHANGELOG

`scripts/prepare-release.mjs` 在发版时会生成版本条目模板，所以**不要**手动加版本标题。把下面两段文案（en 和 zh，内容对应）写进 PR 描述，由维护者在发版时填入 “User-facing” 和 “Developer & Governance” 两节：

- **User-facing**：新增终端工具 sk-tui，随桌面端一起安装，也可以单独下载。在任意目录为工作区配置 skill，在主目录为 agent 配置全局 skill；支持 preset、为单个 agent 配置，以及 `.agents` 通用目录。桌面端启动时会把它发布到 `~/.skills-manager/bin/`，把这个目录加入 PATH 后即可直接使用。
- **Developer & Governance**：
  - 部署编排从 CLI 二进制移到 `core::workspace_ops`，CLI 行为不变。
  - 新增 `plan_project_deploy_with` 和 `ProjectDeployOptions`。
  - sk-tui 作为 `src/bin/sk-tui/` 下的附带二进制。
  - 桥接目录新增 `sk-tui` 和它自己的 stamp `.sk-tui.version`；CLI 的 `.version` 语义不变，`manage-skills` 不受影响。
  - release 新增 `sk-tui-*` 资产，并检查安装包中包含 sk-tui。

## 4. 验收标准

- [ ] 在 fork 中推送一个测试 tag（例如 `v0.0.0-tui-test`），release workflow 全部通过：
  - draft release 中出现 4 个以上 `sk-tui-*` 资产；
  - CLI 资产的名称和数量不变；
  - 1.2 的检查通过。

  测试完成后删除这个 draft release。如果没有条件这样做，在 PR 中说明，由维护者在下一次正式发版前验证。
- [ ] macOS：
  - 独立资产 `sk-tui` 的 `codesign -dvvv` 显示 Developer ID 签名和 runtime 标志（CI 日志中可以看到）；
  - `.app` 的公证结果仍是 Accepted。
- [ ] 安装 deb 后，`sk-tui --version` 输出的版本与 app 一致；启动一次桌面端后，`~/.skills-manager/bin/sk-tui --version` 输出的版本也与 app 一致。
- [ ] 在一台没有安装桌面端的 Linux 机器上，下载 `sk-tui-Linux-x64`，运行 `--version`，并在一个仓库中完成一次部署。参照 M0 Q2 的结论。
- [ ] 中英文 README 的章节结构一致；`npm run lint` 通过。
