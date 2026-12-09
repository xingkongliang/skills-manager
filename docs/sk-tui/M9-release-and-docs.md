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

- [ ] 在 fork 中推送一个测试 tag，release workflow 全部通过：
  - draft release 中出现 4 个以上 `sk-tui-*` 资产；
  - CLI 资产的名称和数量不变；
  - 1.2 的检查通过。

  测试完成后删除这个 draft release。如果没有条件这样做，在 PR 中说明，由维护者在下一次正式发版前验证。

  **没有做，待 GitHub 上的运行。** 这个环境里没有任何 GitHub 凭据（`origin` 在 CNB，没有 `gh`，也没有 token），而且测试 tag 的名字有讲究，见下面“在 GitHub 上跑 release workflow 需要什么”。
- [ ] macOS：
  - 独立资产 `sk-tui` 的 `codesign -dvvv` 显示 Developer ID 签名和 runtime 标志（CI 日志中可以看到）；
  - `.app` 的公证结果仍是 Accepted。

  **没有做，只能在 macOS runner 上验证。** 本地能做到的替代：1.2 的 macOS 分支用替身 `.app` 跑过正反两个方向（`scripts/ci-verify-m9.sh` 的 W1n）；`.app` 里的位置从 tauri-bundler 2.8.0 的源码上确认过（`macos/app.rs` 的 `copy_binaries_to_bundle` 把列表里的每个二进制都放到 `Contents/MacOS/<name>`，见 M0-findings 的 M9 更正）。
- [x] 安装 deb 后，`sk-tui --version` 输出的版本与 app 一致；启动一次桌面端后，`~/.skills-manager/bin/sk-tui --version` 输出的版本也与 app 一致。（Linux 容器里，`apt-get install` 这个 deb：包版本、`/usr/bin/sk-tui --version`、`/usr/bin/skills-manager-cli --version` 都是 1.45.0；在 Xvfb 里启动一次 `/usr/bin/skills-manager`，`~/.skills-manager/bin` 里正好四个文件，两个 stamp 都是 1.45.0，日志里两个二进制各自 `published` 后 `ready`，`~/.skills-manager/bin/sk-tui --version` 是 `sk-tui 1.45.0`。卸载后 `/usr/bin/sk-tui` 消失。）
- [x] 在一台没有安装桌面端的 Linux 机器上，下载 `sk-tui-Linux-x64`，运行 `--version`，并在一个仓库中完成一次部署。参照 M0 Q2 的结论。（本机没有 Docker，分两步做的，都是 1.1 构建出的同一个二进制、按 1.4 的命名暂存为 `sk-tui-Linux-x64`：① `ldd` 只有 libc、libm、libgcc_s、liblzma；在一个只放了 loader、这四个库和这个二进制的 chroot 里，`--version` 输出 `sk-tui 1.45.0`。② 完整的会话需要 `/proc`，chroot 里挂不了，所以在隔离的 HOME 里跑：HOME 下没有 `~/.skills-manager/bin`（从未运行过桌面端），PATH 里没有 app 和 CLI，库和工作区用 release 构建的 CLI 建（alpha 已部署、beta 未部署）；在 pty 里对这个资产按键 `j x Tab j Space a Enter Enter q`，界面依次出现 Plan preview 和 Done，`.claude/skills/beta` 以链接部署，CLI `projects show` 列出 beta。）
- [x] 中英文 README 的章节结构一致；`npm run lint` 通过。（两份 README 新增的 6 个标题层级、位置一一对应，新增小节各 83 行、10 个代码围栏、3 个列表项、8 行表格；`npm run lint`、`npm test`（169 个）、`npm run build` 都通过。）

## 在 GitHub 上跑 release workflow 需要什么

1. **凭据。** 推送分支、tag 和 PR 需要一个对 fork `lekai63/skills-manager` 有写权限的 token（classic PAT 的 `repo` + `workflow`，因为要推送改动的 workflow 文件；或 fine-grained 的 Contents / Pull requests / Workflows 读写，Actions 读）。fork 上从来没有运行过 Actions，第一次要先启用。
2. **测试 tag 必须等于 `v<版本号>`，不能用 `v0.0.0-tui-test`。** `tauri-action` 按 `tagName: v__VERSION__` 创建 draft，也就是 `v1.45.0`；而 1.4 的上传、`verify-updater-assets` 和 `publish-release` 都用 `${{ github.ref_name }}` 按 tag 找这个 release。tag 名和版本不一致时，上传那一步会报 release not found，即使 secrets 齐全。做法：在一个用完即弃的分支上把 package.json、package-lock.json（两处）、tauri.conf.json、Cargo.toml、Cargo.lock 的版本都改成预发布版本（例如 `1.45.0-tui-test.1`，`prepare-release.mjs` 不接受这种写法，要手改），推 tag `v1.45.0-tui-test.1`；不要直接用 `v1.45.0`，免得和上游将来的同名 tag 冲突。
3. **secrets。** release workflow 缺 secret 时是有意失败的（见 “Prepare macOS signing credentials” 的注释）。没有 `TAURI_SIGNING_PRIVATE_KEY` 时五条 leg 都过不了 “Build with Tauri”，也就到不了 1.2 的检查；没有 6 个 Apple secret 时两条 macOS leg 在 “Prepare macOS signing credentials” 就停。所以：
   - 只有 token：能验证 workflow 文件、matrix、“Build CLI and sk-tui binaries” 在五个平台上通过；PR 上的 `test.yml` 还能在 macOS、Windows、Linux 三个平台上第一次编译并测试 sk-tui（需要 PR 的 diff 里包含 `src-tauri/**`，单看 M9 的改动不在它的 paths 里；`frontend.yml` 会因为 package.json 的改动触发）。
   - fork 里再配上自己的 Tauri updater 密钥对（`npm run tauri signer generate`）：Linux x64/arm64 和 Windows 三条 leg 能走到 1.2、1.4，`verify-updater-assets` 按预期因缺 macOS 资产而失败。不确定打包器是否要求私钥与 `tauri.conf.json` 里的 pubkey 相符。
   - 要“全部通过”，必须有和上游相同的 6 个 Apple secret 和 updater 私钥，只有维护者有。

## 实现时决定的事项（与上文有出入，供 review）

1. **1.2 的检查同时核对 CLI，名字改为 “Check sk-tui and the CLI ship in the desktop bundle”，rpm 也查。** 起因是量包体积时的对照实验（详见 M0-findings 的 M9 更正）：tauri-cli 2.10.0 从 `src/bin/` 里最多只取一个二进制，是哪个取决于目录顺序；只有 Cargo.toml 里带 `path` 的 `[[bin]]` 才能让 CLI 和 sk-tui 都进包。所以这个检查守住的是两个二进制，而不是只有 sk-tui。`src-tauri/Cargo.toml` 里那段注释相应重写（只改注释）。
2. **1.2 的实现细节**：包内容的列表先捕获到变量再 `grep -q`，不让 `grep -q` 提前关闭管道（`pipefail` 下会给 dpkg/rpm 带来 SIGPIPE，workflow 里已有同样的注释）；macOS 分支用固定的 `skills-manager.app`，和紧接着的 “Verify macOS signature and notarization” 一致，不用 `find | head -1`；Linux 上 deb 和 rpm 各自用 `dpkg -c` / `rpm -qlp`，两个 runner 上 rpm 都能产出说明 `rpm` 在（上游两次 release 都有 aarch64 和 x86_64 的 rpm）；Windows 分支只打印说明。
3. **1.3、1.4 照计划改成循环**，错误信息里用 `$BIN`。1.4 加了一句注释说明资产名是接口（Homebrew、Scoop 按名字取）。
4. **1.5**：只加计划里的 4 个 `sk-tui-*`，与 CLI 检查的平台集合相同；`sk-tui-Linux-arm64` 会被上传但不断言，和 CLI 的 `Linux-arm64` 一样。
5. **1.6**：body 里没有“下载说明”一类的段落，没有改。
6. **本地脚本**：`run-rust-cli.mjs` 里 `tui*` 和 `cli`/`build`/`install` 走同一条分支，只是 `--bin` 换成 `sk-tui`（`mode?.startsWith('tui')`）。README 的 Build 一节顺带列了 `npm run tui:build`，Install 一节的“所有安装包都自带 CLI”补上了 sk-tui。
7. **README**：“与桌面端同时使用”那一小节的标题没有和 CLI 一节的标题重复（英文 “Running together with the desktop app”，中文 “与桌面端同时运行”），内容是指回 CLI 那一节。另加了三句计划里没有的：需要交互式终端、脚本用 CLI；安装/更新/删除库里的 skill 和编辑 preset 仍在桌面端和 CLI；界面语言跟随桌面端设置，`--lang zh|en` 可覆盖。
8. **CHANGELOG 没有动**（按计划）。第 3 节的两段文案里，“release 新增 `sk-tui-*` 资产，并检查安装包中包含 sk-tui” 请写成“……并检查 deb、rpm 和 `.app` 中同时包含 sk-tui 和 CLI”。
9. 新增 `scripts/ci-verify-m9.sh`（一次性，Linux，root）。它把 release.yml 里步骤的 `run:` 原文读出来、填上 matrix 的值再执行，所以测的就是会发布的那段脚本，不是另抄一份。

## 验收记录（2026-12-09，M9 实现）

在功能分支上开发，尚未提 PR。Linux 容器（Ubuntu 22.04.5，rustc 1.100.1，Tauri CLI 2.10.0，Node 22），没有 Docker，不能 `unshare`/`mount`，`chroot` 可用。

- **workflow 的静态检查**：`actionlint 1.7.7`（带 `shellcheck 0.11.0`，检查所有 `run:` 的表达式和 shell）在改动后的 release.yml 上只有一条告警，是 `verify-updater-assets` 里 HEAD 就有的 `sed 's/^/  /'`（SC2001），没有新增。所有 `run:` 的 `bash -n` 通过。
- **npm**：`npm run lint`、`npm test`（22 个文件 169 个）、`npm run build` 通过。`npm run tui -- --version` → `sk-tui 1.45.0`；`npm run tui:build` 通过；`npm run tui:install` → `/root/.cargo/bin/sk-tui --version` 是 `sk-tui 1.45.0`（验证后已卸载）；`node scripts/run-rust-cli.mjs bogus` 和不带参数都是 `unknown mode`、退出 2。
- **`sh scripts/ci-verify-m9.sh` → `RESULT: M9 acceptance PASS`，40 项全过，约 1 分钟**（构建产物已在时）。它做的是：
  - S：按 1.1 的原命令构建 release，两个二进制的 `--version` 都是 1.45.0，`ldd sk-tui` 只有 libc、libm、libgcc_s、liblzma。
  - W1：把 “Check sk-tui and the CLI ship in the desktop bundle” 的原文按 `ubuntu-22.04 / x86_64-unknown-linux-gnu / Linux-x64` 渲染后执行，对真实的 deb 和 rpm 通过。
  - W1n：同一个步骤在“缺 sk-tui 的 deb”“缺 CLI 的 deb”“缺 sk-tui 的 rpm 列表”“缺 CLI 的 rpm 列表”“两个都没有的 `.app`”“只有 CLI 的 `.app`”上都必须失败，并且点名缺的那个和所在的包；补齐后通过；Windows 分支打印说明后通过。
  - W2、W3：上传步骤的原文配一个记录参数的替身 `gh`，Linux leg 用真实二进制：恰好两个资产，`skills-manager-cli-Linux-x64` 名字不变，两个资产都与构建产物逐字节相同，暂存的 `sk-tui-Linux-x64 --version` 是 `sk-tui 1.45.0`，两条命令都是 `gh release upload v1.45.0 --repo <仓库>`；windows-latest leg 用替身 `.exe`，得到 `skills-manager-cli-Windows-x64.exe` 和 `sk-tui-Windows-x64.exe`。
  - W4：`verify-updater-assets` 的原文配上替身 `curl`，用上游 v1.44.0 的真实 release（28 个资产）和 `latest.json`：加上 sk-tui 之前必须以退出码 1 失败，stderr 里正好是四行 `Missing release asset: sk-tui-*`，没有 CLI 的；加上五个 `sk-tui-*` 之后打印 `Updater assets validation passed`。
  - D、B：见上面勾选的两项。
- **包体积**（M0 Q3 的复测）：deb 25,688,474 → 29,612,820（+3,924,346，+15.28%），rpm 25,686,482 → 29,611,365；`sk-tui` 二进制 10,412,400 字节。数字与测法见 M0-findings 的 M9 更正。
- **Windows 目标的类型检查（本地替代，不等于 CI）**：`rustup target add x86_64-pc-windows-gnu` 加 `mingw-w64`，`cargo check --target x86_64-pc-windows-gnu --bin sk-tui --bin skills-manager-cli` 和 `--tests` 都是 0 error（lib、两个二进制、全部测试 target 的 rmeta 都生成了）。从 Linux 交叉要绕过两处与代码无关的工程问题：`tauri-build` 调 `windres` 时对 Linux 路径里的转义报错，用 `RC_x86_64-pc-windows-gnu` 指向一个只创建输出文件的替身；`tauri-build` 按 `OUT_DIR` 上三级推 target 目录，在 cargo 1.100 的布局下多算了一级，`read_dir(.../debug/build/build)` 报 ENOENT，建一个空目录即可。这只说明代码在 Windows 目标上能通过类型检查，**链接、运行和测试仍然只有 Windows CI 能证明**。
- **没有做**：GitHub Actions 上的任何运行（三平台的 `test.yml`、release workflow、测试 tag）、macOS 上的任何构建和签名、Windows 安装包的内容检查、AppImage 的内容检查。
