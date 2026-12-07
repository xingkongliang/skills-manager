# 云原生开发环境：Rust 侧（sk-tui / cargo test / clippy）在云端编译。
#
# 基础镜像刻意对齐 .github/workflows/test.yml 的 linux-tests（ubuntu-22.04），
# 这样云端 cargo test 的结果与 CI 的 Linux leg 可比。
# 注意：这里只能覆盖 cfg(unix) + cfg(linux)；cfg(windows) / cfg(target_os = "macos")
# 的代码既不编译也不测试，三平台结论仍然只看 GitHub Actions。

FROM ubuntu:22.04 AS base

ENV DEBIAN_FRONTEND=noninteractive
ENV LANG=C.UTF-8
ENV LANGUAGE=C.UTF-8

# 下面几处是 `curl … | sh` / `curl … | bash`。默认的 /bin/sh 没有 pipefail，
# curl 失败时管道右侧照样执行，会得到一个半装好的工具链。显式用 bash + pipefail。
SHELL ["/bin/bash", "-o", "pipefail", "-c"]

# 1. Tauri 编译期系统依赖。
#    前四个与 test.yml 的 linux-tests 完全一致；其余是构建 vendored 依赖
#    （git2 的 vendored-openssl、keyring 的 vendored libdbus、rusqlite 的 bundled
#    sqlite）以及 openssh-server（VSCode / Cursor / CodeBuddy 客户端 Remote-SSH）所需的工具。
#    刻意不加 --no-install-recommends：实测会少装 83 个包（gstreamer 插件、libgtk-3-bin、
#    gnupg 等）。编译期头文件都来自 -dev 包的 Depends，理论上不受影响，但这个镜像的
#    目的就是与 CI 的 Linux leg 对齐，少一层差异比省镜像体积重要。
#    git 2.34（Ubuntu 22.04 自带）与 GitHub runner 的行为不一致：
#    git_fetcher 的 partial-clone 测试会因此失败。装 git-core PPA，
#    与 GitHub Actions 的 Linux leg 对齐。
RUN apt-get update && apt-get install -y \
      software-properties-common \
      libwebkit2gtk-4.1-dev \
      libappindicator3-dev \
      librsvg2-dev \
      patchelf \
      build-essential \
      pkg-config \
      libssl-dev \
      ca-certificates \
      curl \
      openssh-server \
      unzip \
    && add-apt-repository -y ppa:git-core/ppa \
    && apt-get update \
    && apt-get install -y git \
    && rm -rf /var/lib/apt/lists/*

# 2. Rust stable（含 clippy / rustfmt）。
#    sk-tui 每个 PR 都要跑 cargo clippy -- -D warnings，所以 clippy 必须是默认组件。
ENV RUSTUP_HOME=/root/.rustup \
    CARGO_HOME=/root/.cargo \
    PATH=/root/.cargo/bin:$PATH
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
      | sh -s -- -y --default-toolchain stable --profile default \
    && rustc --version && cargo --version && cargo clippy --version

# 3. Node 22，与 frontend.yml 的 node-version 对齐。
RUN curl -fsSL https://deb.nodesource.com/setup_22.x | bash - \
    && apt-get install -y --no-install-recommends nodejs \
    && rm -rf /var/lib/apt/lists/* \
    && node --version && npm --version

# 4. code-server：装了就走单容器模式，WebIDE 与开发环境同容器。
#    code-server 本身必须装成功，否则没有 WebIDE。
RUN curl -fsSL https://code-server.dev/install.sh | sh \
    && code-server --version

#    扩展是锦上添花：装不上不该让整个镜像构建失败（那会连带 Rust 工具链一起起不来）。
#    预装 rust-analyzer 是因为在 WebIDE 里读 5 万行 Rust，没有跳转和补全基本没法工作。
RUN for ext in cnbcool.cnb-welcome rust-lang.rust-analyzer dbaeumer.vscode-eslint mhutchie.git-graph; do \
      code-server --install-extension "$ext" \
        || echo "WARN: 扩展 $ext 安装失败，继续（可在 WebIDE 里手动装）"; \
    done

# 5. CodeBuddy Code，提供 codebuddy 命令，可在浏览器里用 CodeBuddy Web。
RUN npm install -g @tencent-ai/codebuddy-code

# 6. 让 cargo 的输出在 WebIDE 终端里可读，并保留 panic 的完整栈。
ENV CARGO_TERM_COLOR=always \
    RUST_BACKTRACE=1

# 7. 非 root 测试用户。
#    cli_bridge 的 `chmod 0500` 测试在 root 下不生效（root 仍能删除目录），
#    GitHub 的 Linux runner 也是非 root。让 tester 能读 Rust 工具链，
#    并能在 warm 阶段之后写 cargo registry。
RUN useradd -m -u 1001 tester \
    && chgrp tester /root \
    && chmod 750 /root \
    && chgrp -R tester /root/.cargo /root/.rustup \
    && chmod -R g+rX /root/.cargo /root/.rustup

# ─────────────────────────────────────────────────────────────────────────────
# warm 阶段：把 cargo registry 预热进镜像。
#
# 为什么需要：src-tauri/target 与 /root/.cargo 都能靠 .cnb.yml 的 volumes 缓存，
# 但那只在单个构建节点内有效（docs.cnb.cool/zh/build/pipeline-cache.md）。
# 节点调度一变就退回冷启动。registry 本身不大，却要下载 729 个 crate 的元数据与源码，
# 放进镜像层就能跨节点复用。
#
# 只 COPY 清单文件，不 COPY 源码：这样任何 src/** 改动都不会让镜像失效。
# 版本哈希由 .cnb.yml 的 versionBy 决定（见那里），Cargo.lock 不变则镜像复用。
#
# 注意 by 列表必须包含下面 COPY 的每个文件，否则构建上下文里没有它们，
# COPY 会直接失败（docs.cnb.cool/zh/build/grammar.md#pipeline-build）。
FROM base AS warm

WORKDIR /opt/warm
COPY src-tauri/Cargo.toml src-tauri/Cargo.lock ./src-tauri/
COPY package.json package-lock.json ./

# cargo fetch 也要先解析 manifest，而 Cargo.toml 声明了 [lib] name = "app_lib" 与
# default-run = "skills-manager"，所以三个入口文件必须存在。实测缺任何一个都会让整层失败：
#   缺 src/lib.rs                  → can't find library `app_lib`
#   缺 src/main.rs + bin 入口       → default-run target `skills-manager` not found
# 建空占位即可：fetch 只读 manifest，不编译。实测补齐后 --locked 26 秒通过，registry 约 1.2 GB。
RUN mkdir -p src-tauri/src/bin \
    && : > src-tauri/src/lib.rs \
    && : > src-tauri/src/main.rs \
    && : > src-tauri/src/bin/skills-manager-cli.rs

# cargo fetch 只解析并下载依赖，不编译，所以这里不需要系统库之外的任何东西。
# 失败就让镜像构建失败：宁可不产出缓存，也不要产出一个"看起来有缓存其实没有"的镜像。
# --locked：lock 与 manifest 不一致时直接失败，而不是悄悄改写 lock。
RUN cargo fetch --manifest-path src-tauri/Cargo.toml --locked

# 前端依赖同样预热。--ignore-scripts 避免在这里跑生命周期脚本
# （本仓库没有，但预热层不该有副作用）。
RUN npm ci --ignore-scripts

# cargo fetch 刚以 root 身份补齐了 registry；重新把写权限交给 tester，
# 否则非 root 的 cargo test 无法更新索引和 .package-cache。
RUN chgrp -R tester /root/.cargo \
    && chmod -R g+rX /root/.cargo \
    && chmod -R g+rwX /root/.cargo
