#!/bin/sh
# One-off M8 acceptance verification for the sk-tui review branch, in the
# shape of scripts/ci-verify-m7.sh: the "manual" acceptance items of
# docs/sk-tui/M8-bridge-copy.md run reproducibly, and without a display.
#
# The desktop app's bridge step is run by the ignored test
# core::cli_bridge::tests::the_real_binaries_publish_through_ensure_bridge,
# with the real skills-manager-cli and sk-tui copied next to the lib test
# executable (where the app has them). sk-tui itself is driven through a pty,
# from the bridge directory it was published to.
#
# Run:  sh scripts/ci-verify-m8.sh     (repo root, any POSIX sh; Linux)
# Everything happens under an isolated HOME. LANG is forced to C.UTF-8, so a
# session shows English unless it passes `--lang zh`.
#
# Sections:
#   A. cargo build; the M4 static rule (no fs write/remove/create_dir in
#      src/bin/sk-tui outside its tests)
#   B. fixture (isolated HOME): a git repo registered as a workspace, with one
#      library skill deployed to it
#   P. the bridge step, as at desktop start-up: both binaries published, each
#      with its stamp, each reported ready
#   V. `sk-tui --version` from the bridge directory
#   R. sk-tui from the bridge directory opens the TUI in the workspace
#   U. `.sk-tui.version` emptied: sk-tui refuses (exit 2) in en and zh;
#      `--version` still answers; the CLI copy and its stamp are untouched
#   S. the bridge step again: the stamp is back and sk-tui runs; `.version`
#      and the CLI copy never changed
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

# ---------------------------------------------------------------- A. build ---
note '=== A: cargo build + static fs rule ==='
if cargo build --locked --manifest-path src-tauri/Cargo.toml \
     --bin sk-tui --bin skills-manager-cli >/tmp/v8-build.log 2>&1; then
  note 'build ok'
else
  fail 'cargo build failed'; tail -n 20 /tmp/v8-build.log; exit 1
fi
CLI="$PWD/src-tauri/target/debug/skills-manager-cli"
SKTUI_SRC="$PWD/src-tauri/target/debug/sk-tui"
VERSION=$("$CLI" --version | awk '{print $NF}')
[ -n "$VERSION" ] || { fail 'cannot read the version from skills-manager-cli --version'; exit 1; }
note "version $VERSION"

# The lib test executable, as cargo placed it (its directory is where the real
# binaries are copied to, as if it were the app binary).
if cargo test --locked --manifest-path src-tauri/Cargo.toml --lib --no-run \
     --message-format=json >/tmp/v8-testbin.json 2>/tmp/v8-testbin.err; then
  LIBTEST=$(python3 - <<'PY'
import json
for line in open('/tmp/v8-testbin.json'):
    try:
        m = json.loads(line)
    except ValueError:
        continue
    # The lib built as a unit test: `test: true` in its profile, an executable.
    if (m.get('reason') == 'compiler-artifact'
            and m.get('target', {}).get('name') == 'app_lib'
            and m.get('profile', {}).get('test')
            and m.get('executable')):
        print(m['executable'])
PY
)
fi
if [ -n "$LIBTEST" ] && [ -x "$LIBTEST" ]; then
  note "lib test executable: $LIBTEST"
else
  fail 'could not find the lib test executable'; tail -n 20 /tmp/v8-testbin.err; exit 1
fi

WRITES=$(grep -rnE 'fs::remove|fs::write|create_dir' src-tauri/src/bin/sk-tui \
         | grep -v 'target/' | awk -F: '
           { file=$1; line=$2 }
           { cmd="awk -v n=" line " \x27NR<=n && /#\\[cfg\\(test\\)\\]/ {t=1} END {print t+0}\x27 " file;
             cmd | getline t; close(cmd); if (t==0) print $0 }' | wc -l)
if [ "${WRITES:-0}" = 0 ]; then
  pass 'M4 rule still holds: no fs write/remove/create_dir outside #[cfg(test)]'
else
  fail "fs write/remove/create_dir outside tests: $WRITES"; RC=1
fi
# The one file the TUI reads itself is SKILL.md (skill_doc.rs), read-only; the
# bridge stamp is read by the library (cli_bridge::sk_tui_copy_status).
READS=$(grep -rnE 'fs::read|File::open' src-tauri/src/bin/sk-tui | grep -v 'target/' \
        | grep -v 'skill_doc.rs' | awk -F: '
          { file=$1; line=$2 }
          { cmd="awk -v n=" line " \x27NR<=n && /#\\[cfg\\(test\\)\\]/ {t=1} END {print t+0}\x27 " file;
            cmd | getline t; close(cmd); if (t==0) print $0 }' | wc -l)
[ "${READS:-0}" = 0 ] && pass 'the TUI reads no file but SKILL.md, read-only' \
  || { fail "other reads outside tests: $READS"; RC=1; }

# -------------------------------------------------------------- B. fixture ---
note '=== B: fixture (isolated HOME) ==='
TD=$(mktemp -d /tmp/sk-tui-m8.XXXXXX); W="$TD/world"; H="$TD/home"
export HOME="$H"
ROWS=34; COLS=160      # must match the `stty` line in run_session
mkdir -p "$H" "$H/.claude" "$W/repo" "$W/fx/alpha"
printf -- '---\nname: alpha\ndescription: Work with PDF files\ntags:\n  - docs\n---\n# alpha\n' \
  > "$W/fx/alpha/SKILL.md"
git config --file "$H/.gitconfig" user.name m8-verify
git config --file "$H/.gitconfig" user.email m8@example.invalid
git -C "$W/repo" init -q

FXFAIL=0
"$CLI" --json skills install "$W/fx/alpha" --local >/dev/null 2>&1 \
  || { fail 'fixture: skills install alpha'; FXFAIL=1; }
"$CLI" --json projects add "$W/repo" >/dev/null 2>&1 \
  || { fail 'fixture: projects add'; FXFAIL=1; }
"$CLI" --json projects deploy "$W/repo" alpha --agent claude_code >/dev/null 2>&1 \
  || { fail 'fixture: projects deploy alpha'; FXFAIL=1; }
[ "$FXFAIL" = 0 ] && note "fixture ready (HOME=$H)" || { fail 'fixture incomplete'; exit 1; }

run_session() { # $1 label  $2 dir  $3 logfile  [sk-tui arguments...]
  label=$1; dir=$2; log=$3; shift 3; extra="$*"
  sed 's/#.*//' | while IFS=' ' read -r k d; do
    [ -n "$k" ] || continue
    [ "$k" = SP ] && k=' '
    printf '%b' "$k"; sleep "${d:-0.5}"
  done | timeout 120 script -qec \
    "stty rows $ROWS cols $COLS; cd '$dir' && exec '$SKTUI' $extra" "$log" >/dev/null 2>&1
  ec=$?
  if [ "$ec" = 0 ]; then
    pass "$label: session exited 0"
  else
    fail "$label: session exit code $ec"
  fi
  strip "$log" > "${log%.log}.txt"
  dump_frames "$log" >> "${log%.log}.txt" 2>/dev/null || true
}

dump_frames() { # $1 raw log; ROWS/COLS must match the session's stty
  python3 - "$1" "$ROWS" "$COLS" <<'PY'
import re, sys, unicodedata
path, rows, cols = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
raw = open(path, 'rb').read().decode('utf-8', 'replace')
grid = [[' '] * cols for _ in range(rows)]
r = c = 0
out = []
seq = re.compile(r'\x1b\[([0-9;?]*)([A-Za-z])')

def snap(tag=''):
    out.append('---- frame%s' % tag)
    for line in grid:
        s = ''.join(line).rstrip()
        if s:
            out.append(s)

i, n = 0, len(raw)
while i < n:
    ch = raw[i]
    if ch == '\x1b':
        m = seq.match(raw, i)
        if m:
            params, cmd = m.group(1), m.group(2)
            if cmd == 'H':
                p = params.split(';')
                r = int(p[0]) - 1 if p and p[0].isdigit() else 0
                c = int(p[1]) - 1 if len(p) > 1 and p[1].isdigit() else 0
            elif cmd == 'J':
                mode = params.lstrip('?')
                if mode in ('', '0', '2', '3'):
                    for rr in range(rows):
                        for cc in range(cols):
                            grid[rr][cc] = ' '
                    if mode in ('2', '3'):
                        r = c = 0
                elif mode == '1':
                    for rr in range(0, r + 1):
                        for cc in range(cols):
                            grid[rr][cc] = ' '
            elif cmd == 'K':
                for cc in range(c, cols):
                    grid[r][cc] = ' '
            elif cmd in 'hl':
                if '25' in params or '1049' in params:
                    snap()
            elif cmd == 'A':
                r -= int(params or 1)
            elif cmd == 'B':
                r += int(params or 1)
            elif cmd == 'C':
                c += int(params or 1)
            elif cmd == 'D':
                c -= int(params or 1)
            i = m.end()
            continue
        i += 1
        continue
    if ch == '\r':
        c = 0
    elif ch == '\n':
        r += 1
        c = 0
    elif ch == '\b':
        c = max(0, c - 1)
    elif ch == '\t':
        c = min(cols - 1, (c // 8 + 1) * 8)
    elif ch >= ' ':
        # A wide character (Chinese, in the --lang zh sessions) fills two
        # cells: the second is left empty so the line still joins right.
        w = 2 if unicodedata.east_asian_width(ch) in 'WF' else 1
        if 0 <= r < rows and 0 <= c < cols:
            grid[r][c] = ch
            if w == 2 and c + 1 < cols:
                grid[r][c + 1] = ''
        c += w
    i += 1
snap(' final')
print('\n'.join(out))
PY
}

expect() { # $1 = file, rest = substrings that must appear
  log=$1; shift
  for s in "$@"; do
    if grep -qF -- "$s" "$log"; then
      note "$log contains: $s"
    else
      fail "$log missing: $s"
    fi
  done
}
# inode, size, mtime of each file: whether a later step replaced it.
fstat() { # GNU coreutils, or BSD stat as on macOS
  if stat -c '%i' "$1" >/dev/null 2>&1; then stat -c '%i %s %Y' "$@"; else stat -f '%i %z %m' "$@"; fi
}
refuse() { # $1 = file, rest = substrings that must NOT appear
  log=$1; shift
  for s in "$@"; do
    if grep -qF -- "$s" "$log"; then
      fail "$log unexpectedly contains: $s"
    else
      note "$log correctly lacks: $s"
    fi
  done
}

# ------------------------------------------------- P. the bridge step, once ---
note '=== P: the bridge step, as at desktop start-up ==='
BR="$H/.skills-manager/bin"
# Beside the test executable, as the bundle has them beside the app binary.
APPDIR=$(dirname "$(readlink -f "$LIBTEST")")
LIBTEST=$(readlink -f "$LIBTEST")
cp "$SKTUI_SRC" "$APPDIR/sk-tui" && cp "$CLI" "$APPDIR/skills-manager-cli" \
  || { fail 'could not copy the binaries next to the test executable'; exit 1; }

bridge_step() { # what `tauri::async_runtime::spawn_blocking` runs at start-up
  SKILLS_MANAGER_BRIDGE_E2E_HOME="$H" "$LIBTEST" \
    --ignored the_real_binaries_publish_through_ensure_bridge
}

if bridge_step >"$TD/step1.log" 2>&1; then
  pass 'the bridge step ran both binaries (ignored test passed)'
else
  fail 'the bridge step failed'; cat "$TD/step1.log"
fi
ls -la "$BR" >"$TD/bin-after-p.txt" 2>&1
cat "$TD/bin-after-p.txt"
for f in skills-manager-cli .version sk-tui .sk-tui.version; do
  [ -e "$BR/$f" ] && pass "$BR/$f exists" || fail "$BR/$f is missing"
done
[ -x "$BR/skills-manager-cli" ] && pass 'skills-manager-cli is executable' \
  || fail 'skills-manager-cli is not executable'
[ -x "$BR/sk-tui" ] && pass 'sk-tui is executable' || fail 'sk-tui is not executable'
[ "$(cat "$BR/.version")" = "$VERSION" ] && pass ".version is $VERSION" \
  || fail ".version is '$(cat "$BR/.version")', expected $VERSION"
[ "$(cat "$BR/.sk-tui.version")" = "$VERSION" ] && pass ".sk-tui.version is $VERSION" \
  || fail ".sk-tui.version is '$(cat "$BR/.sk-tui.version")', expected $VERSION"
# Nothing staged is left behind.
[ "$(ls -A "$BR" | wc -l)" = 4 ] && pass 'exactly those four files' \
  || { fail "unexpected files in $BR"; ls -A "$BR"; }
# What must not change for the rest of the run: the CLI copy and its stamp.
fstat "$BR/skills-manager-cli" "$BR/.version" >"$TD/cli-before.txt"
CLI_SHA=$(cat "$BR/.version"; cat "$BR/skills-manager-cli" | sha256sum)

# ------------------------------------------------------- V. --version works ---
note '=== V: sk-tui --version from the bridge directory ==='
out=$("$BR/sk-tui" --version 2>"$TD/v.err"); ec=$?
if [ "$ec" = 0 ] && [ "$out" = "sk-tui $VERSION" ]; then
  pass "sk-tui --version prints 'sk-tui $VERSION' and exits 0"
else
  fail "sk-tui --version: exit $ec, output '$out'"; cat "$TD/v.err"
fi

# ------------------------------------------------- R. sk-tui opens the TUI ---
note '=== R: sk-tui from the bridge directory opens the TUI ==='
SKTUI="$BR/sk-tui"
run_session 'M8-R' "$W/repo" "$TD/r.log" <<'KEYS'
? 1.2      # the help: proof that the TUI is up and taking keys
\033 0.6   # Esc closes it
q 0.6
KEYS
expect "$TD/r.txt" 'Anywhere' 'alpha'
refuse "$TD/r.txt" 'will not run' '不会运行' 'needs an interactive terminal'
[ "$(grep -c '^---- frame' "$TD/r.txt")" -ge 2 ] && pass 'several frames were drawn' \
  || fail 'the session drew no frames'

# ------------------------------------------- U. the stamp emptied: refusal ---
note '=== U: .sk-tui.version emptied: sk-tui refuses, the CLI does not notice ==='
: > "$BR/.sk-tui.version"
out=$("$BR/sk-tui" --print-context 2>"$TD/u-en.err"); ec=$?
if [ "$ec" = 2 ] && [ -z "$out" ] && grep -qF 'was not published completely' "$TD/u-en.err" \
   && grep -qF 'Open the Skills Manager desktop app once' "$TD/u-en.err"; then
  pass 'en: refuses with exit 2, the message on stderr, nothing on stdout'
else
  fail "en: exit $ec, stdout '$out'"; cat "$TD/u-en.err"
fi
out=$("$BR/sk-tui" --lang zh --print-context 2>"$TD/u-zh.err"); ec=$?
if [ "$ec" = 2 ] && [ -z "$out" ] && grep -qF '没有完整发布' "$TD/u-zh.err" \
   && grep -qF '请先打开一次 Skills Manager 桌面端' "$TD/u-zh.err"; then
  pass 'zh: the same refusal in Chinese (--lang, before the desktop setting is readable)'
else
  fail "zh: exit $ec, stdout '$out'"; cat "$TD/u-zh.err"
fi
# An ordinary start, without a terminal: the refusal comes first.
out=$("$BR/sk-tui" 2>"$TD/u-plain.err"); ec=$?
if [ "$ec" = 2 ] && grep -qF 'was not published completely' "$TD/u-plain.err" \
   && ! grep -qF 'needs an interactive terminal' "$TD/u-plain.err"; then
  pass 'a plain start is refused before anything else'
else
  fail "plain start: exit $ec"; cat "$TD/u-plain.err"
fi
out=$("$BR/sk-tui" --version 2>"$TD/u-v.err"); ec=$?
if [ "$ec" = 0 ] && [ "$out" = "sk-tui $VERSION" ]; then
  pass '--version still answers while the copy is refused'
else
  fail "sk-tui --version while unstamped: exit $ec, output '$out'"
fi
out=$("$BR/skills-manager-cli" --version 2>&1); ec=$?
[ "$ec" = 0 ] && [ "$out" = "skills-manager-cli $VERSION" ] && pass 'the CLI copy still runs' \
  || fail "skills-manager-cli from the bridge: exit $ec, '$out'"
[ "$(cat "$BR/.version")" = "$VERSION" ] && pass '.version still names the version' \
  || fail ".version is '$(cat "$BR/.version")'"

# ------------------------------------------------------- S. the step again ---
note '=== S: the bridge step again: the stamp is back; the CLI copy never moved ==='
if bridge_step >"$TD/step2.log" 2>&1; then
  pass 'the bridge step ran again'
else
  fail 'the second bridge step failed'; cat "$TD/step2.log"
fi
ls -la "$BR" >"$TD/bin-after-s.txt" 2>&1
cat "$TD/bin-after-s.txt"
[ "$(cat "$BR/.sk-tui.version")" = "$VERSION" ] && pass ".sk-tui.version is $VERSION again" \
  || fail ".sk-tui.version is '$(cat "$BR/.sk-tui.version")' after the second step"
fstat "$BR/skills-manager-cli" "$BR/.version" >"$TD/cli-after.txt"
if cmp -s "$TD/cli-before.txt" "$TD/cli-after.txt" \
   && [ "$CLI_SHA" = "$(cat "$BR/.version"; cat "$BR/skills-manager-cli" | sha256sum)" ]; then
  pass '.version and skills-manager-cli are the very same files as after P (fast path)'
else
  fail 'the CLI copy or .version changed across the sk-tui republish'
  cat "$TD/cli-before.txt" "$TD/cli-after.txt"
fi
# A third step: everything current, nothing copied.
fstat "$BR/sk-tui" "$BR/.sk-tui.version" >"$TD/tui-before.txt"
bridge_step >"$TD/step3.log" 2>&1 || { fail 'the third bridge step failed'; cat "$TD/step3.log"; }
fstat "$BR/sk-tui" "$BR/.sk-tui.version" >"$TD/tui-after.txt"
if cmp -s "$TD/tui-before.txt" "$TD/tui-after.txt"; then
  pass 'a launch with both current copies copies nothing'
else
  fail 'the third step replaced sk-tui although it was current'
fi
run_session 'M8-S' "$W/repo" "$TD/s.log" <<'KEYS'
? 1.2
\033 0.6
q 0.6
KEYS
expect "$TD/s.txt" 'Anywhere' 'alpha'
refuse "$TD/s.txt" 'will not run' '不会运行'

# ------------------------------------------------------------------ wrap up ---
rm -f "$APPDIR/sk-tui" "$APPDIR/skills-manager-cli"
rm -rf "$BR"          # ~1 GB of debug binaries; the listings above are kept
note "logs and frame dumps in $TD"
if [ "$RC" = 0 ]; then echo "RESULT: M8 acceptance PASS"; else echo "RESULT: M8 acceptance FAIL"; fi
exit $RC
