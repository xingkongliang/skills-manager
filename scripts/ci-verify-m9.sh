#!/bin/sh
# One-off M9 acceptance verification for the sk-tui review branch, in the
# shape of scripts/ci-verify-m8.sh: what docs/sk-tui/M9-release-and-docs.md
# asks to be observed on a Linux box is run reproducibly, and without a
# display.
#
# Run:  sh scripts/ci-verify-m9.sh     (repo root, any POSIX sh; Linux. The deb
# is installed in B and a chroot is used in D: both need root)
# Everything that touches a HOME does so under an isolated one.
#
# Sections:
#   S. the standalone binaries, built exactly as "Build CLI and sk-tui
#      binaries" builds them: both answer --version with the package's
#      version, and sk-tui needs no shared library beyond the C runtime
#      (M0 Q2, re-measured on the final binary)
#   W. release.yml's own step text, read back from the workflow file and run
#      here with the matrix values filled in, so the script under test is the
#      one that ships:
#      W1 "Check sk-tui and the CLI ship in the desktop bundle": the real deb
#         and rpm
#      W1n the same step failing where it should: a package without sk-tui,
#         one without the CLI, an .app without either
#      W2 the upload loop, Linux leg, with a stand-in gh
#      W3 the upload loop, windows-latest leg, with stand-in .exe files
#      W4 verify-updater-assets against the previous public release: fails
#         naming the four sk-tui assets, passes once they are in the list
#   D. sk-tui-Linux-x64 on a machine without the desktop app: --version in a
#      chroot holding the binary, the C runtime and nothing else from this
#      box; then one deployment finished in a repository through a pty, in an
#      isolated HOME where no desktop app has ever run
#   B. the deb, installed: /usr/bin/sk-tui --version equals the package's
#      version; the desktop app started once under Xvfb publishes sk-tui and
#      its stamp to ~/.skills-manager/bin
#   Z. sizes, for the record
set -u
cd "$(dirname "$0")/.." || exit 1
export GIT_CONFIG_NOSYSTEM=1
export LANG=C.UTF-8
export TERM="${TERM:-xterm-256color}"

RC=0
pass() { echo "[verify] PASS: $*"; }
fail() { echo "[verify] FAIL: $*"; RC=1; }
note() { echo "[verify] $*"; }

ESC=$(printf '\033')
strip() {
  sed -e "s/${ESC}\[[0-9;?]*[A-Za-z]/ /g" \
      -e "s/${ESC}[()][A-B0]/ /g" \
      -e "s/${ESC}[78]/ /g" \
      -e 's/\r//g' "$1" | tr -s ' '
}

TRIPLE=x86_64-unknown-linux-gnu
REL="src-tauri/target/$TRIPLE/release"
BUNDLE="$REL/bundle"
UPSTREAM=xingkongliang/skills-manager
VERSION=$(node -p "require('./package.json').version")
CARGO_VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' src-tauri/Cargo.toml | head -n 1)
TAURI_VERSION=$(node -p "require('./src-tauri/tauri.conf.json').version")
if [ "$VERSION" = "$CARGO_VERSION" ] && [ "$VERSION" = "$TAURI_VERSION" ]; then
  note "version $VERSION in package.json, Cargo.toml and tauri.conf.json"
else
  fail "versions differ: package.json $VERSION, Cargo.toml $CARGO_VERSION, tauri.conf.json $TAURI_VERSION"
fi

TD=$(mktemp -d /tmp/sk-tui-m9.XXXXXX)
export HOME="$TD/home-shell"; mkdir -p "$HOME"
note "work dir: $TD"

# Shared libraries a binary loads, by soname: the vdso and the loader are
# left out, and the loader is listed on its own.
sonames() { ldd "$1" | awk '{print $1}' | grep -v -e '^linux-vdso' -e 'ld-linux'; }
loader_of() { ldd "$1" | awk '$1 ~ /ld-linux/ {print $1; exit}'; }

# --------------------------------------------------------------- S. binaries ---
note '=== S: the standalone binaries ==='
if [ ! -x "$REL/skills-manager-cli" ] || [ ! -x "$REL/sk-tui" ]; then
  note 'building, as "Build CLI and sk-tui binaries" does (release profile; slow)'
  cargo build --release --manifest-path src-tauri/Cargo.toml \
    --bin skills-manager-cli --bin sk-tui --target "$TRIPLE" > "$TD/build.log" 2>&1 \
    || { fail 'cargo build --release'; tail -n 20 "$TD/build.log"; exit 1; }
fi
for BIN in skills-manager-cli sk-tui; do
  out=$("$REL/$BIN" --version 2>&1); ec=$?
  if [ "$ec" = 0 ] && [ "$out" = "$BIN $VERSION" ]; then
    pass "$BIN --version: '$out'"
  else
    fail "$BIN --version: exit $ec, '$out'"
  fi
done
LOADER=$(loader_of "$REL/sk-tui")
SKTUI_LIBS=$(sonames "$REL/sk-tui")
note "ldd sk-tui: $LOADER $(printf '%s ' $SKTUI_LIBS)"
BASIC='^(libc\.so\.6|libgcc_s\.so\.1|libm\.so\.6|liblzma\.so\.5)$'
OTHER=$(printf '%s\n' $SKTUI_LIBS | grep -Ev "$BASIC" || true)
if [ -z "$OTHER" ]; then
  pass 'S: sk-tui loads nothing but the C runtime (libc, libgcc_s, libm, liblzma)'
else
  fail "S: sk-tui also needs: $(printf '%s ' $OTHER)"
fi

# ------------------------------------------------------- W0. step text, tools ---
note '=== W0: reading the steps back from release.yml ==='
step_script() { # $1 = step name: its `run: |` block, dedented
  awk -v name="$1" '
    index($0, "      - name: " name) == 1 { grab = 1; next }
    grab && index($0, "      - name: ") == 1 { exit }
    grab && $0 == "        run: |" { inrun = 1; next }
    inrun && index($0, "          ") == 1 { print substr($0, 11); next }
    inrun && $0 == "" { print ""; next }
    inrun { exit }
  ' .github/workflows/release.yml
}
render_step() { # $1 step, $2 out file, $3 platform, $4 target, $5 label
  step_script "$1" | sed \
    -e 's/\${{ matrix\.platform }}/'"$3"'/g' \
    -e 's/\${{ matrix\.target }}/'"$4"'/g' \
    -e 's/\${{ matrix\.label }}/'"$5"'/g' \
    -e 's/\${{ github\.ref_name }}/v'"$VERSION"'/g' \
    -e 's|\${{ github\.repository }}|example/skills-manager|g' > "$2"
  if [ ! -s "$2" ]; then fail "could not read step '$1' from release.yml"; exit 1; fi
  if grep -q '\${{' "$2"; then fail "step '$1' still has an unrendered expression"; cat "$2"; exit 1; fi
  note "step '$1': $(wc -l < "$2" | tr -d ' ') lines, rendered for $3 / $4 / $5"
}

# ------------------------------------------------ W1. the bundle check, for real ---
note '=== W1: Check sk-tui and the CLI ship in the desktop bundle (deb, rpm) ==='
if ls "$BUNDLE"/deb/*.deb >/dev/null 2>&1 && ls "$BUNDLE"/rpm/*.rpm >/dev/null 2>&1; then
  note 'using the deb and rpm already in the bundle directory'
else
  if ! command -v rpmbuild >/dev/null 2>&1; then
    fail 'rpmbuild is not installed, so the rpm cannot be built (apt-get install rpm)'; exit 1
  fi
  note 'building the deb and rpm, as "Build with Tauri" does (release profile; slow)'
  # createUpdaterArtifacts is off only because this box has no updater key: it
  # changes the .sig and updater archives, not the package contents (M0).
  npm run -s tauri build -- --target "$TRIPLE" --bundles deb,rpm \
    --config '{"bundle":{"createUpdaterArtifacts":false}}' > "$TD/tauri.log" 2>&1 \
    || { fail 'tauri build'; tail -n 30 "$TD/tauri.log"; exit 1; }
fi
DEB=$(ls "$BUNDLE"/deb/*.deb 2>/dev/null | head -n 1)
RPM=$(ls "$BUNDLE"/rpm/*.rpm 2>/dev/null | head -n 1)
[ -n "$DEB" ] || { fail "no .deb in $BUNDLE/deb"; exit 1; }
[ -n "$RPM" ] || { fail "no .rpm in $BUNDLE/rpm"; exit 1; }
note "deb: $DEB ($(stat -c %s "$DEB") bytes)"
note "rpm: $RPM ($(stat -c %s "$RPM") bytes)"

BUNDLE_STEP='Check sk-tui and the CLI ship in the desktop bundle'
render_step "$BUNDLE_STEP" "$TD/w1.sh" ubuntu-22.04 "$TRIPLE" Linux-x64
if bash --noprofile --norc -eo pipefail "$TD/w1.sh" > "$TD/w1.out" 2> "$TD/w1.err"; then
  pass 'W1: the step passes on the real deb and rpm'; sed 's/^/    /' "$TD/w1.out"
else
  fail 'W1: the step failed on the real deb and rpm'; cat "$TD/w1.out" "$TD/w1.err"
fi
note 'what the packages carry under /usr/bin:'
dpkg -c "$DEB" | grep '/usr/bin/' | awk '{print "    deb " $NF}'
rpm -qlp "$RPM" 2>/dev/null | grep '/usr/bin/' | sed 's/^/    rpm /'

# ------------------------------------------------------ W1n. the check can fail ---
note '=== W1n: the same step must fail when a binary is not there ==='
# Tauri 2.10.0 really does produce such packages when Cargo.toml lacks sk-tui's
# `[[bin]] ... path` (see the comment above that section): one of src/bin's two
# binaries is dropped, depending on the directory order.
FT=m9-fake-triple
FS="$TD/scratch"; FREL="src-tauri/target/$FT/release/bundle"; FB="$FS/$FREL"
MAC="$FB/macos/skills-manager.app/Contents/MacOS"
mkdir -p "$FB/deb" "$FB/rpm" "$MAC" "$TD/fakebin" "$TD/debs"
# Debs rebuilt from the real one, each without one of the two binaries; they
# are kept outside $FB because the step looks at every *.deb there.
for drop in sk-tui skills-manager-cli; do
  rm -rf "$TD/debroot"
  if dpkg-deb -R "$DEB" "$TD/debroot" && rm -f "$TD/debroot/usr/bin/$drop" \
     && dpkg-deb -b "$TD/debroot" "$TD/debs/no-$drop.deb" >/dev/null 2>&1 \
     && ! dpkg -c "$TD/debs/no-$drop.deb" | grep -q "usr/bin/$drop\$"; then
    note "a deb without $drop was rebuilt"
  else
    fail "W1n: could not rebuild the deb without $drop"; RC=1
  fi
done
: > "$FB/rpm/norpm.rpm"                      # the stand-in rpm never reads it
# rpm(1) is replaced so that the listing is whatever the test needs.
mk_rpm() { # $@ = the paths besides /usr/bin/skills-manager that the stand-in rpm(1) lists
  {
    echo '#!/bin/sh'
    echo 'echo /usr/bin/skills-manager'
    for p in "$@"; do echo "echo $p"; done
  } > "$TD/fakebin/rpm"
  chmod +x "$TD/fakebin/rpm"
}
mk_rpm /usr/bin/skills-manager-cli /usr/bin/sk-tui
stage_deb() { rm -f "$FB"/deb/*.deb; cp "$1" "$FB/deb/stage.deb"; }
# The step runs from $FS (it prints relative paths, like $FREL); its exit
# status lands in bsec, its output in w.out / w.err.
run_bundle_step() { # $1 = script
  ( cd "$FS" && PATH="$TD/fakebin:$PATH" bash --noprofile --norc -eo pipefail "$1" ) > "$TD/w.out" 2> "$TD/w.err"
  bsec=$?
}
expect_pass() { # $1 = label
  if [ "$bsec" = 0 ]; then pass "W1n: $1: passes"; else fail "W1n: $1: expected a pass, got exit $bsec"; cat "$TD/w.err"; fi
}
expect_missing() { # $1 = label, $2 = binary, $3 = package path as the step prints it
  if [ "$bsec" != 0 ] && grep -qF "$2 is missing from $3" "$TD/w.err"; then
    pass "W1n: $1: fails, naming $2 in $(basename "$3")"
  else
    fail "W1n: $1: expected '$2 is missing from $3', got exit $bsec"; cat "$TD/w.err"
  fi
}
render_step "$BUNDLE_STEP" "$TD/w1n.sh" ubuntu-22.04 "$FT" Linux-x64
stage_deb "$DEB"
run_bundle_step "$TD/w1n.sh"; expect_pass 'the real deb plus a full rpm listing'
stage_deb "$TD/debs/no-sk-tui.deb"
run_bundle_step "$TD/w1n.sh"; expect_missing 'deb without sk-tui' sk-tui "$FREL/deb/stage.deb"
stage_deb "$TD/debs/no-skills-manager-cli.deb"
run_bundle_step "$TD/w1n.sh"; expect_missing 'deb without the CLI' skills-manager-cli "$FREL/deb/stage.deb"
stage_deb "$DEB"
mk_rpm /usr/bin/skills-manager-cli
run_bundle_step "$TD/w1n.sh"; expect_missing 'rpm listing without sk-tui' sk-tui "$FREL/rpm/norpm.rpm"
mk_rpm /usr/bin/sk-tui
run_bundle_step "$TD/w1n.sh"; expect_missing 'rpm listing without the CLI' skills-manager-cli "$FREL/rpm/norpm.rpm"
# The macOS branch, on a stand-in .app: the branch logic only, Linux cannot
# build a real bundle.
render_step "$BUNDLE_STEP" "$TD/w1m.sh" macos-latest "$FT" macOS-arm64
run_bundle_step "$TD/w1m.sh"
expect_missing 'an .app with neither' skills-manager-cli "$FREL/macos/skills-manager.app/Contents/MacOS"
printf '#!/bin/sh\necho stand-in\n' > "$MAC/skills-manager-cli"; chmod +x "$MAC/skills-manager-cli"
run_bundle_step "$TD/w1m.sh"
expect_missing 'an .app without sk-tui' sk-tui "$FREL/macos/skills-manager.app/Contents/MacOS"
printf '#!/bin/sh\necho stand-in\n' > "$MAC/sk-tui"; chmod +x "$MAC/sk-tui"
run_bundle_step "$TD/w1m.sh"; expect_pass 'the macOS branch, once Contents/MacOS has both'
# The Windows branch has nothing to look at and says so.
render_step "$BUNDLE_STEP" "$TD/w1w.sh" windows-latest x86_64-pc-windows-msvc Windows-x64
run_bundle_step "$TD/w1w.sh"
if [ "$bsec" = 0 ] && grep -q 'Not inspecting the Windows installer' "$TD/w.out"; then
  pass 'W1n: the Windows branch passes with its note'
else
  fail 'W1n: the Windows branch'; cat "$TD/w.out" "$TD/w.err"
fi

# ----------------------------------------------------------- W2, W3. the upload ---
note '=== W2, W3: Upload CLI and sk-tui binaries to draft release ==='
# The stand-in gh records its arguments and keeps what it was handed.
printf '%s\n' '#!/bin/sh' \
  'echo "gh $*" >> "$GH_CALLS"' \
  'for arg in "$@"; do' \
  '  case "$arg" in "$RUNNER_TEMP"/*) cp "$arg" "$GH_DIR/$(basename "$arg").up";; esac' \
  'done' > "$TD/fakebin/gh"
chmod +x "$TD/fakebin/gh"
UPSTEP='Upload CLI and sk-tui binaries to draft release'
upload_leg() { # $1 leg, $2 platform, $3 target, $4 label, $5 extension or empty
  ul=$1; up=$2; ut=$3; ulabel=$4; ext=$5
  ur="$FS/src-tauri/target/$ut/release"; mkdir -p "$ur" "$TD/rt-$ul" "$TD/uploaded-$ul"
  for b in skills-manager-cli sk-tui; do
    if [ -n "$ext" ]; then printf 'stand-in %s\n' "$b" > "$ur/$b$ext"; else cp "$REL/$b" "$ur/$b"; fi
  done
  render_step "$UPSTEP" "$TD/up-$ul.sh" "$up" "$ut" "$ulabel"
  ( cd "$FS" && PATH="$TD/fakebin:$PATH" GH_TOKEN=not-used GH_CALLS="$TD/gh-$ul.calls" \
      GH_DIR="$TD/uploaded-$ul" RUNNER_TEMP="$TD/rt-$ul" \
      bash --noprofile --norc -eo pipefail "$TD/up-$ul.sh" ) > "$TD/up-$ul.out" 2> "$TD/up-$ul.err"
  uec=$?
  if [ "$uec" = 0 ]; then pass "$ul: the step exits 0"; else fail "$ul: exit $uec"; cat "$TD/up-$ul.err"; fi
  sed 's/^/    /' "$TD/gh-$ul.calls" 2>/dev/null
  if grep -qF -- '--repo example/skills-manager' "$TD/gh-$ul.calls" 2>/dev/null \
     && grep -qF -- "release upload v$VERSION " "$TD/gh-$ul.calls" 2>/dev/null; then
    pass "$ul: both uploads go to the tag v$VERSION in the repository"
  else
    fail "$ul: wrong tag or repository in the gh calls"
  fi
}
# Linux: the real binaries, so what was staged is what would ship.
upload_leg linux ubuntu-22.04 "$TRIPLE" Linux-x64 ''
for a in skills-manager-cli-Linux-x64 sk-tui-Linux-x64; do
  if [ ! -f "$TD/uploaded-linux/$a.up" ]; then
    fail "W2: $a was not uploaded"
  elif cmp -s "$TD/uploaded-linux/$a.up" "$REL/${a%-Linux-x64}"; then
    pass "W2: $a is byte for byte the built binary"
  else
    fail "W2: $a differs from the built binary"
  fi
done
if [ "$(ls "$TD/uploaded-linux" | wc -l | tr -d ' ')" = 2 ]; then
  pass 'W2: exactly two assets; the CLI keeps its name'
else
  fail 'W2: unexpected assets:'; ls "$TD/uploaded-linux"
fi
out=$("$TD/uploaded-linux/sk-tui-Linux-x64.up" --version 2>&1)
if [ "$out" = "sk-tui $VERSION" ]; then pass "W2: sk-tui-Linux-x64 --version: '$out'"; else fail "W2: '$out'"; fi
# Windows: stand-ins, for the .exe branch of the naming.
upload_leg windows windows-latest x86_64-pc-windows-msvc Windows-x64 .exe
for a in skills-manager-cli-Windows-x64.exe sk-tui-Windows-x64.exe; do
  if [ -f "$TD/uploaded-windows/$a.up" ]; then pass "W3: $a"; else fail "W3: $a was not uploaded"; fi
done
if [ "$(ls "$TD/uploaded-windows" | wc -l | tr -d ' ')" = 2 ]; then
  pass 'W3: exactly two assets'
else
  fail 'W3: unexpected assets:'; ls "$TD/uploaded-windows"
fi

# ------------------------------------------------ W4. verify-updater-assets ---
note '=== W4: verify-updater-assets against the previous public release ==='
REAL_CURL=$(command -v curl)
PREV=""
if [ -n "$REAL_CURL" ] && command -v jq >/dev/null 2>&1 \
   && "$REAL_CURL" -fsSL -H 'Accept: application/vnd.github+json' \
      "https://api.github.com/repos/$UPSTREAM/releases/latest" > "$TD/prev-release.json" 2> "$TD/prev.err"; then
  PREV=$(jq -r .tag_name "$TD/prev-release.json" 2>/dev/null)
  "$REAL_CURL" -fsSL -o "$TD/latest.json" \
    "https://github.com/$UPSTREAM/releases/download/$PREV/latest.json" 2> /dev/null || PREV=""
fi
if [ -n "$PREV" ] && [ -s "$TD/latest.json" ]; then
  note "previous release: $PREV, $(jq '.assets | length' "$TD/prev-release.json") assets"
  # The step lists releases and keeps the one with the tag, so: an array.
  jq -s . "$TD/prev-release.json" > "$TD/releases-before.json"
  # The same release with the five sk-tui assets the new upload step adds.
  jq -s '.[0].assets as $a | [.[0] | .assets = ($a + [
      {"name":"sk-tui-macOS-arm64"}, {"name":"sk-tui-macOS-x64"},
      {"name":"sk-tui-Windows-x64.exe"}, {"name":"sk-tui-Linux-x64"},
      {"name":"sk-tui-Linux-arm64"}])]' "$TD/prev-release.json" > "$TD/releases-after.json"
  # The stand-in curl serves the two files the step fetches.
  # (-o comes after the URL on the step's command line, so it is read first.)
  printf '%s\n' '#!/bin/sh' \
    'out=/dev/stdout' \
    'prev=' \
    'for arg in "$@"; do' \
    '  case "$prev" in -o) out="$arg";; esac' \
    '  prev="$arg"' \
    'done' \
    'for arg in "$@"; do' \
    '  case "$arg" in' \
    '    */releases/assets/*) cat "$FIXTURES/latest.json" > "$out"; exit 0;;' \
    '    */"releases?per_page="*) cat "$FIXTURES/releases.json" > "$out"; exit 0;;' \
    '  esac' \
    'done' \
    'echo "stand-in curl: unexpected arguments: $*" >&2; exit 22' > "$TD/fakebin/curl"
  chmod +x "$TD/fakebin/curl"
  render_step 'Validate updater metadata and signatures' "$TD/verify.sh" ubuntu-latest "$TRIPLE" Linux-x64
  cp "$TD/releases-before.json" "$TD/releases.json"
  ( cd "$FS" && PATH="$TD/fakebin:$PATH" GITHUB_TOKEN=not-used REPO="$UPSTREAM" TAG="$PREV" \
      FIXTURES="$TD" bash -e "$TD/verify.sh" ) > "$TD/verify-before.out" 2> "$TD/verify-before.err"
  vec=$?
  missing=$(grep -c '^Missing release asset: sk-tui-' "$TD/verify-before.err")
  if [ "$vec" = 1 ] && [ "$missing" = 4 ] \
     && ! grep -q 'Missing release asset: skills-manager-cli' "$TD/verify-before.err"; then
    pass "W4: on the assets of $PREV the job fails, naming exactly the four sk-tui assets"
    grep '^Missing' "$TD/verify-before.err" | sed 's/^/    /'
  else
    fail "W4: expected exit 1 with four sk-tui assets missing, got exit $vec and $missing"
    cat "$TD/verify-before.out" "$TD/verify-before.err"
  fi
  cp "$TD/releases-after.json" "$TD/releases.json"
  ( cd "$FS" && PATH="$TD/fakebin:$PATH" GITHUB_TOKEN=not-used REPO="$UPSTREAM" TAG="$PREV" \
      FIXTURES="$TD" bash -e "$TD/verify.sh" ) > "$TD/verify-after.out" 2> "$TD/verify-after.err"
  vec=$?
  if [ "$vec" = 0 ] && grep -q 'Updater assets validation passed' "$TD/verify-after.out"; then
    pass 'W4: with the sk-tui assets in the list the job passes'
  else
    fail 'W4: expected the job to pass once the assets are there'
    cat "$TD/verify-after.out" "$TD/verify-after.err"
  fi
else
  note 'could not fetch the previous release from GitHub (or no jq): W4 skipped'
  head -n 3 "$TD/prev.err" 2>/dev/null
fi

# ------------------------------------------- D. no desktop app, a bare machine ---
note '=== D: sk-tui-Linux-x64 where no desktop app is ==='
ASSET="$TD/sk-tui-Linux-x64"; cp "$REL/sk-tui" "$ASSET"; chmod +x "$ASSET"
# A chroot with the staged asset and the C runtime and nothing else from this
# box: no GTK, no WebKit, no /proc, no configuration.
JAIL="$TD/jail"; mkdir -p "$JAIL/minlib"; cp "$ASSET" "$JAIL/sk-tui"
for so in $SKTUI_LIBS; do
  for d in /lib/x86_64-linux-gnu /usr/lib/x86_64-linux-gnu /lib /usr/lib; do
    if [ -e "$d/$so" ]; then cp -L "$d/$so" "$JAIL/minlib/$so"; break; fi
  done
  [ -f "$JAIL/minlib/$so" ] || { fail "D: cannot find $so for the chroot"; }
done
cp -L "$LOADER" "$JAIL/minlib/ld-linux-x86-64.so.2"
note "the chroot holds: $(ls "$JAIL" "$JAIL/minlib" | tr '\n' ' ')"
out=$(chroot "$JAIL" /minlib/ld-linux-x86-64.so.2 --library-path /minlib /sk-tui --version 2>&1); ec=$?
if [ "$ec" = 0 ] && [ "$out" = "sk-tui $VERSION" ]; then
  pass "D: in the chroot: sk-tui --version -> '$out'"
else
  fail "D: --version in the chroot: exit $ec, '$out'"
fi

# A whole session needs /proc (std locates the running executable through it),
# which every real Linux box has mounted and this chroot cannot, so that part
# runs on the box: an isolated HOME no desktop app has ever run under, a PATH
# without the app and the CLI, and the staged asset itself. The library and
# the workspace are set up with the CLI, as on a server or in WSL.
H2="$TD/home-standalone"; W2="$TD/world2"
mkdir -p "$H2/.claude" "$W2/repo" "$W2/fx/alpha" "$W2/fx/beta"
printf -- '---\nname: alpha\ndescription: Work with PDF files\ntags:\n  - docs\n---\n# alpha\n' \
  > "$W2/fx/alpha/SKILL.md"
printf -- '---\nname: beta\ndescription: Work with Rust crates\ntags:\n  - rust\n---\n# beta\n' \
  > "$W2/fx/beta/SKILL.md"
git -C "$W2/repo" init -q
CLI="$REL/skills-manager-cli"
fx=0
HOME="$H2" "$CLI" --json skills install "$W2/fx/alpha" --local >/dev/null 2>&1 || fx=1
HOME="$H2" "$CLI" --json skills install "$W2/fx/beta" --local >/dev/null 2>&1 || fx=1
HOME="$H2" "$CLI" --json projects add "$W2/repo" >/dev/null 2>&1 || fx=1
HOME="$H2" "$CLI" --json projects deploy "$W2/repo" alpha --agent claude_code >/dev/null 2>&1 || fx=1
if [ "$fx" = 0 ]; then
  note 'fixture ready (library: alpha, beta; alpha deployed to the workspace)'
else
  fail 'D: the fixture could not be set up'
fi
if [ -e "$H2/.skills-manager/bin" ]; then
  fail 'D: the HOME has a bridge directory; it should have no desktop app'
else
  pass 'D: no ~/.skills-manager/bin in that HOME: no desktop app has ever run there'
fi
if [ -e "$W2/repo/.claude/skills/beta" ]; then
  fail 'D: beta is deployed before the session'
else
  note 'D: beta is not in the workspace before the session'
fi

# Keys: down to .claude/skills (the universal .agents/skills row is first
# since M6), only that target, beta in the Skills pane, preview, run.
ROWS=34; COLS=160
run_asset_session() { # $1 = log; the keys are read from stdin
  rslog=$1
  sed 's/#.*//' | while IFS=' ' read -r k d; do
    [ -n "$k" ] || continue
    [ "$k" = SP ] && k=' '
    printf '%b' "$k"; sleep "${d:-0.5}"
  done | timeout 120 script -qec \
    "stty rows $ROWS cols $COLS; cd '$W2/repo' && HOME='$H2' PATH=/usr/bin:/bin exec '$ASSET'" \
    "$rslog" >/dev/null 2>&1
}
run_asset_session "$TD/d.log" <<'KEYS'
j 1.5      # .claude/skills (Claude Code); the first frame is still "Loading…"
x 0.8      # only this target
\t 0.6     # focus Skills
j 0.4      # alpha -> beta
SP 0.6     # beta -> pending +1
a 1.5      # the plan preview
\r 1.5     # execute: Working -> Result
\r 0.6     # dismiss the result popup
q 0.6
KEYS
ec=$?
if [ "$ec" = 0 ]; then pass 'D: the session exited 0'; else fail "D: session exit code $ec"; fi
strip "$TD/d.log" > "$TD/d.txt"
for s in 'Plan preview' 'Done' 'beta'; do
  if grep -qF -- "$s" "$TD/d.txt"; then note "D: the session shows: $s"; else fail "D: the session never showed: $s"; fi
done
BETA="$W2/repo/.claude/skills/beta"
if [ -f "$BETA/SKILL.md" ]; then
  if [ -L "$BETA" ]; then kind="link"; else kind="copy"; fi
  pass "D: beta deployed: .claude/skills/beta ($kind)"
else
  fail 'D: .claude/skills/beta was not deployed'
fi
out=$(HOME="$H2" "$CLI" --json projects show "$W2/repo" 2>&1)
if printf '%s' "$out" | grep -q '"beta"'; then
  pass 'D: the CLI lists beta in the project after the session'
else
  fail "D: the CLI does not list beta: $(printf '%s' "$out" | head -c 300)"
fi
note "frame log: $TD/d.log"

# --------------------------------------------------- B. the deb, and the app ---
note '=== B: the deb installed, then the desktop app started once ==='
if [ "$(id -u)" != 0 ] || ! command -v apt-get >/dev/null 2>&1; then
  note 'not root, or no apt-get: section B skipped'
else
  H3="$TD/home-desktop"; mkdir -p "$H3"
  apt-get update -qq > /dev/null 2>&1
  if DEBIAN_FRONTEND=noninteractive apt-get install -y -qq "$PWD/$DEB" > "$TD/apt-install.log" 2>&1; then
    pass 'B: apt-get install of the deb'
  else
    fail 'B: apt-get install of the deb'; tail -n 15 "$TD/apt-install.log"
  fi
  pkgv=$(dpkg-query -W -f '${Version}' skills-manager 2>/dev/null)
  if [ "$pkgv" = "$VERSION" ]; then pass "B: installed package version $pkgv"
  else fail "B: installed package version '$pkgv', expected $VERSION"; fi
  for b in sk-tui skills-manager-cli; do
    out=$("/usr/bin/$b" --version 2>&1); ec=$?
    if [ "$ec" = 0 ] && [ "$out" = "$b $VERSION" ]; then
      pass "B: /usr/bin/$b --version: '$out'"
    else
      fail "B: /usr/bin/$b --version: exit $ec, '$out'"
    fi
  done
  if PATH=/usr/bin:/bin command -v sk-tui >/dev/null 2>&1; then
    pass 'B: sk-tui resolves on a plain PATH (/usr/bin), with no PATH change'
  else
    fail 'B: sk-tui is not on a plain PATH after installing the deb'
  fi

  # The app, once. It publishes both binaries at start-up and then keeps
  # running until killed.
  BR="$H3/.skills-manager/bin"
  HOME="$H3" WEBKIT_DISABLE_COMPOSITING_MODE=1 WEBKIT_DISABLE_DMABUF_RENDERER=1 \
    setsid xvfb-run -a -s '-screen 0 1280x800x24' /usr/bin/skills-manager > "$TD/app.log" 2>&1 &
  app=$!
  i=0
  while [ "$i" -lt 80 ]; do
    [ -f "$BR/.sk-tui.version" ] && [ -f "$BR/.version" ] && break
    sleep 0.5; i=$((i + 1))
  done
  sleep 2
  # The whole session (xvfb-run, Xvfb, the app) shares $app as its process
  # group. /bin/kill: dash's builtin rejects `-- -<pgid>`.
  /bin/kill -TERM -- "-$app" 2>&1
  i=0
  while [ "$i" -lt 20 ] && kill -0 "$app" 2>/dev/null; do sleep 0.5; i=$((i + 1)); done
  if kill -0 "$app" 2>/dev/null; then
    note 'the session is still up after SIGTERM; SIGKILL'
    /bin/kill -KILL -- "-$app" 2>&1
  fi
  wait "$app" 2>/dev/null
  note "the app ran for about $((i / 2)) s before both stamps appeared (log: $TD/app.log)"
  if [ "$(ls -A "$BR" 2>/dev/null | wc -l | tr -d ' ')" = 4 ] \
     && [ -f "$BR/skills-manager-cli" ] && [ -f "$BR/sk-tui" ] \
     && [ "$(cat "$BR/.version")" = "$VERSION" ] \
     && [ "$(cat "$BR/.sk-tui.version")" = "$VERSION" ]; then
    pass "B: after one start, ~/.skills-manager/bin holds both binaries and both stamps = $VERSION"
  else
    fail 'B: the bridge directory after one start:'; ls -la "$BR" 2>&1
  fi
  out=$("$BR/sk-tui" --version 2>&1); ec=$?
  if [ "$ec" = 0 ] && [ "$out" = "sk-tui $VERSION" ]; then
    pass "B: ~/.skills-manager/bin/sk-tui --version: '$out'"
  else
    fail "B: bridge sk-tui --version: exit $ec, '$out'"
  fi
  grep -rh 'bridge:' "$H3" 2>/dev/null | sed 's/^/    /' | head -n 6

  if DEBIAN_FRONTEND=noninteractive apt-get remove -y -qq skills-manager > "$TD/apt-remove.log" 2>&1 \
     && [ ! -e /usr/bin/sk-tui ]; then
    pass 'B: package removed again'
  else
    fail 'B: could not remove the package'; tail -n 5 "$TD/apt-remove.log"
  fi
fi

# ------------------------------------------------------------------- Z. sizes ---
note '=== Z: sizes ==='
note "sk-tui (release, $(uname -m)):            $(printf '%12s' "$(stat -c %s "$REL/sk-tui")") bytes"
note "skills-manager-cli (release):     $(printf '%12s' "$(stat -c %s "$REL/skills-manager-cli")") bytes"
note "skills-manager (release):         $(printf '%12s' "$(stat -c %s "$REL/skills-manager" 2>/dev/null || echo '?')") bytes"
note "deb:                               $(printf '%12s' "$(stat -c %s "$DEB")") bytes"
note "rpm:                               $(printf '%12s' "$(stat -c %s "$RPM")") bytes"

echo
if [ "$RC" = 0 ]; then echo "RESULT: M9 acceptance PASS ($TD)"; else echo "RESULT: M9 acceptance FAIL ($TD)"; fi
exit "$RC"
