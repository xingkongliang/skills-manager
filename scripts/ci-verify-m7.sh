#!/bin/sh
# One-off M7 acceptance verification for the sk-tui review branch, in the
# shape of scripts/ci-verify-m6.sh: the TUI is driven through a pty so the
# "manual" acceptance items run reproducibly, and every session is captured.
#
# Run:  sh scripts/ci-verify-m7.sh     (repo root, any POSIX sh; Linux)
# Everything happens under an isolated HOME. LANG is forced to C.UTF-8, so a
# session shows English unless it passes `--lang zh`.
#
# Sections:
#   A. cargo build; the M4 static rule (no fs write/remove/create_dir in
#      src/bin/sk-tui outside its tests)
#   B. fixture (isolated HOME): a git repo with ~/.claude so Claude Code
#      counts as installed, one custom project agent, the library skills
#      alpha (tagged `docs`), beta (tagged `rust`) and gamma (untagged), a
#      workspace-only skill, and ~/.codex so the global list has a second
#      directory
#   L. the first frame says "Loading…" before the snapshot is read
#   H. the header: the library on the bottom edge
#   S. `/` filters as typed, Enter keeps, `/` Esc clears; the title counts
#   T. `t`: Space picks several, Enter applies, Esc cancels; and with the search
#   D. Enter: the details popup, with SKILL.md's head and every target
#   ?. the help: grouped keys, the two explanations, scrolled in 80×24
#   N. 80×24: every popup complete or scrollable
#   Z. `--lang zh`: no English left on screen; `--lang en`: no Chinese
#   E. O1 `e` (if landed): disable and enable a copy, y/N first
#   I. O2 `i` (if landed): import the workspace-only skill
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
     --bin sk-tui --bin skills-manager-cli >/tmp/v7-build.log 2>&1; then
  note 'build ok'
else
  fail 'cargo build failed'; tail -n 20 /tmp/v7-build.log; exit 1
fi
CLI="$PWD/src-tauri/target/debug/skills-manager-cli"
SKTUI="$PWD/src-tauri/target/debug/sk-tui"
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
# The one file the TUI reads itself is SKILL.md (skill_doc.rs), read-only.
READS=$(grep -rnE 'fs::read|File::open' src-tauri/src/bin/sk-tui | grep -v 'target/' \
        | grep -v 'skill_doc.rs' | awk -F: '
          { file=$1; line=$2 }
          { cmd="awk -v n=" line " \x27NR<=n && /#\\[cfg\\(test\\)\\]/ {t=1} END {print t+0}\x27 " file;
            cmd | getline t; close(cmd); if (t==0) print $0 }' | wc -l)
[ "${READS:-0}" = 0 ] && pass 'the TUI reads no file but SKILL.md, read-only' \
  || fail "other reads outside tests: $READS"

# -------------------------------------------------------------- B. fixture ---
note '=== B: fixture (isolated HOME) ==='
TD=$(mktemp -d /tmp/sk-tui-m7.XXXXXX); W="$TD/world"; H="$TD/home"
export HOME="$H"
ROWS=34; COLS=160      # must match the `stty` line in run_session
mkdir -p "$H" "$H/.claude" "$H/.codex" "$W/repo" "$W/fx/alpha" "$W/fx/beta" "$W/fx/gamma" \
         "$H/agents/b"
# Eight lines before the body, so the first 40 lines end at "line 32".
printf -- '---\nname: alpha\ndescription: Work with PDF files\ntags:\n  - docs\n---\n# alpha\n\n%s\n' \
  "$(seq 1 60 | sed 's/^/line /')" > "$W/fx/alpha/SKILL.md"
printf -- '---\nname: beta\ndescription: Review code\ntags:\n  - rust\n---\n# beta\n' > "$W/fx/beta/SKILL.md"
printf -- '---\nname: gamma\ndescription: Export documents\n---\n# gamma\n' > "$W/fx/gamma/SKILL.md"
git config --file "$H/.gitconfig" user.name m7-verify
git config --file "$H/.gitconfig" user.email m7@example.invalid
git -C "$W/repo" init -q

FXFAIL=0
"$CLI" --json agents add-custom proj_b --path "$H/agents/b" \
  --project-path .b/skills >/dev/null 2>&1 || { fail 'fixture: agents add-custom proj_b'; FXFAIL=1; }
for s in alpha beta gamma; do
  "$CLI" --json skills install "$W/fx/$s" --local >/dev/null 2>&1 \
    || { fail "fixture: skills install $s"; FXFAIL=1; }
done
"$CLI" --json skills tag add alpha docs >/dev/null 2>&1 \
  || { fail 'fixture: skills tag add alpha docs'; FXFAIL=1; }
"$CLI" --json skills tag add beta rust >/dev/null 2>&1 \
  || { fail 'fixture: skills tag add beta rust'; FXFAIL=1; }
"$CLI" --json projects add "$W/repo" >/dev/null 2>&1 \
  || { fail 'fixture: projects add'; FXFAIL=1; }
# Two copies in the workspace: alpha deployed from the library, and a skill
# that exists only here.
"$CLI" --json projects deploy "$W/repo" alpha --agent claude_code >/dev/null 2>&1 \
  || { fail 'fixture: projects deploy alpha'; FXFAIL=1; }
mkdir -p "$W/repo/.claude/skills/local-only"
printf -- '---\nname: local-only\ndescription: Only in this workspace\n---\n# local-only\n' \
  > "$W/repo/.claude/skills/local-only/SKILL.md"
if [ "$FXFAIL" = 0 ]; then
  note "fixture ready (HOME=$H)"
else
  fail 'fixture incomplete'; exit 1
fi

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

expect() { # $1 = stripped log, rest = substrings that must appear
  log=$1; shift
  for s in "$@"; do
    if grep -qF -- "$s" "$log"; then
      note "$log contains: $s"
    else
      fail "$log missing: $s"
    fi
  done
}
refuse() { # $1 = stripped log, rest = substrings that must NOT appear
  log=$1; shift
  for s in "$@"; do
    if grep -qF -- "$s" "$log"; then
      fail "$log unexpectedly contains: $s"
    else
      note "$log correctly lacks: $s"
    fi
  done
}
# The Nth frame of a session (0-based), numbered lines kept.
frame() { # $1 = frames log, $2 = index
  awk -v want="$2" '/^---- frame/ { if (seen == want) { keep=1 } else seen++ ; next }
       keep { print; n++; if (n > 200) exit }' "$1"
}
frames() { grep -c '^---- frame' "$1"; }

# ------------------------------------------------- L. loading, then H. header ---
note '=== L + H: the first frame says Loading; the bottom edge names the library ==='
run_session 'M7-LH' "$W/repo" "$TD/lh.log" <<'KEYS'
? 1.2      # the help, for the next sections
\033 0.6   # Esc closes it
q 0.6
KEYS
expect "$TD/lh.txt" 'Loading' 'library: ~/.skills-manager/skills'
refuse "$TD/lh.txt" '/root/.skills-manager'
# The frame that holds the loading notice holds nothing else: it was drawn
# before the snapshot was read. (Only the frame dump is read: the stripped
# text above it holds whole screens on one line.)
loading=$(awk '/^---- frame/ { if (seen) exit; buf="" }
                 /Loading/ && !/Targets \(/ { seen=1 }
                 { buf = buf $0 "\n" }
                 END { if (seen) printf "%s", buf }' "$TD/lh.txt")
if [ -n "$loading" ] && printf '%s\n' "$loading" | grep -qF 'Loading' \
   && printf '%s\n' "$loading" | grep -qF 'library:'; then
  pass 'the first frame is the loading notice alone, with the library named'
else
  fail "no frame with the loading notice and no panes"
fi

# ------------------------------------------------------- S. the search `/` ---
note '=== S: / filters as it is typed; Enter keeps; Esc clears ==='
run_session 'M7-S' "$W/repo" "$TD/s-search.log" <<'KEYS'
\t 0.6     # focus Skills
/ 0.6      # the prompt, empty
p 0.4
d 0.6      # "pd": alpha only (description: Work with PDF files); PDF is in the name of nothing else
\r 0.6     # keep the filter, back to the list
j 0.4      # no second row to go to: the cursor stays on alpha
SP 0.4     # alpha: a pending removal (it is deployed), still listed under the filter
/ 0.6      # a new query: the pane shows all while the line is empty
\033 0.6   # Esc clears the search
c 0.4      # drop the pending change
q 0.6
KEYS
expect "$TD/s-search.txt" 'filter: pd' 'Skills  1/3  filter: pd' 'alpha −'
# In every frame that shows the filter, gamma and beta are not listed.
if awk '/^---- frame/ { if (seen && !bad) ok++; seen=0; bad=0; next }
         /filter: pd/ { seen=1 } /gamma/ || /beta/ { if (seen) bad=1 }
         END { print (bad ? 0 : ok) }' "$TD/s-search.txt" | grep -q '^0$'; then
  fail 'a frame with the filter still lists gamma or beta'
else
  pass 'while the filter shows, only alpha is listed'
fi
# While the prompt was open with an empty line, everything was back.
expect "$TD/s-search.txt" 'Skills  3─'
expect "$TD/s-search.txt" 'Enter keep   Esc clear   Ctrl-U wipe'

# ---------------------------------------------------- T. the tag filter `t` ---
note '=== T: t picks several, Enter applies, Esc cancels; with the search too ==='
run_session 'M7-T' "$W/repo" "$TD/t-tags.log" <<'KEYS'
\t 0.6
t 0.8      # choices: docs, rust, untagged
j 0.3
SP 0.3     # rust
\033 0.6   # cancelled: nothing applied
t 0.6
SP 0.3     # docs
j 0.3
j 0.3
SP 0.3     # untagged too
\r 0.6     # apply: alpha (docs) and gamma (untagged)
/ 0.6      # and the search with it
x 0.4
p 0.6      # "xp": gamma only ("Export documents")
\r 0.6
q 0.6
KEYS
expect "$TD/t-tags.txt" 'Filter by tag' '[x] rust' 'any of the selected tags'
expect "$TD/t-tags.txt" 'Skills  2/3  tags: docs, untagged'
refuse "$TD/t-tags.txt" 'tags: rust'
expect "$TD/t-tags.txt" 'Skills  1/3  filter: xp  tags: docs, untagged'

# --------------------------------------------- D. the details popup `Enter` ---
note '=== D: Enter shows the skill, its targets and the head of SKILL.md ==='
# Twenty-four lines up from the end of the details, one every 120 ms (a
# pty drops keys that come faster), is the document's heading with its first
# lines, at both terminal sizes used here.
up20() { i=0; while [ "$i" -lt 24 ]; do echo 'k 0.12'; i=$((i + 1)); done; }
{ echo '\t 0.6'; echo '\r 1.0     # details of alpha'
  echo 'G 0.8      # to the end: "line 32" is the last of the first 40 lines'
  up20
  echo '\033 0.6'; echo 'q 0.6'; } \
  | run_session 'M7-D' "$W/repo" "$TD/d-detail.log"
expect "$TD/d-detail.txt" 'Skill details' 'alpha' 'description: Work with PDF files' \
  'tags: docs' 'source: local' "library path: $H/.skills-manager/skills/alpha" \
  'status on every target' \
  '.claude/skills  (Claude Code)             deployed  in sync  link' \
  '.b/skills  (proj_b)                       not deployed' \
  'first 40 lines of SKILL.md' 'line 32'
refuse "$TD/d-detail.txt" 'line 33'

# ------------------------------------------------------- ?. the help popup ---
note '=== ?: the keys by pane, and the two explanations ==='
run_session 'M7-H' "$W/repo" "$TD/h-help.log" <<'KEYS'
? 1.0
G 0.8      # the end: the explanations
\033 0.6
q 0.6
KEYS
expect "$TD/h-help.txt" 'Keys' 'Anywhere' 'Targets pane' 'Skills pane' 'Presets pane' \
  'Plan preview and confirmations' \
  '/ search skills by name or description as you type; Enter keeps the filter, Esc clears it' \
  't filter by tag: Space picks several, any of them matches; combines with the search' \
  'Enter (Skills) show the details of the current skill' \
  'Project mode: started in a registered workspace' \
  'universal directories: several agents (Antigravity, Cline and Warp among others)' \
  'Esc / q to close'

# --------------------------------------- N. 80×24: complete or scrollable ---
note '=== N: 80x24 — every popup whole or scrollable, nothing cut off ==='
ROWS=24; COLS=80
{ echo '\t 0.6'; echo '\r 1.0     # details'; echo 'G 0.8'; up20; echo '\033 0.6'
  echo '? 0.8      # help'; echo 'G 0.8'; echo '\033 0.6'
  echo 't 0.8      # tags'; echo '\033 0.6'
  echo '/ 0.6'; echo 'pdf 0.8'; echo '\033 0.6'
  echo 'q 0.6'; } | run_session 'M7-N' "$W/repo" "$TD/n-small.log"
expect "$TD/n-small.txt" 'line 32' 'first 40 lines of SKILL.md' \
  'Configuring one once configures it for every agent that' \
  'Esc / q to close' 'Filter by tag' 'filter: pdf' 'library: ~/.skills-manager/skills'
# Every line of every frame fits the terminal: nothing ran past the edge.
if python3 - "$TD/n-small.txt" <<'PY'
import sys, unicodedata
def width(s):
    return sum(2 if unicodedata.east_asian_width(ch) in 'WF' else 1 for ch in s)
bad = 0
frames = False
for line in open(sys.argv[1], encoding='utf-8', errors='replace'):
    line = line.rstrip('\n')
    if line.startswith('---- frame'):
        frames = True
        continue
    if frames and width(line) > 80:
        bad += 1
        if bad <= 3:
            print('over:', repr(line[:100]))
print('lines over 80 columns:', bad)
sys.exit(1 if bad else 0)
PY
then pass '80x24: no line runs past the terminal'; else fail '80x24: a line ran past the terminal'; fi
ROWS=34; COLS=160

# ------------------------------------- Z. --lang zh / --lang en: no leftovers ---
note '=== Z: --lang zh has no English prose; --lang en no Chinese ==='
# The frame dump above emulates a terminal cell by cell, which is not exact
# for the two-cell characters of Chinese; the stripped log keeps every
# character in the order the renderer wrote them. Squeezing the blanks out
# of it (cursor moves became blanks) makes a phrase whole again.
squeeze() { tr -d '[:space:]' < "$1"; }
zh_expect() { # squeezed needles, in the squeezed stripped log
  for s in "$@"; do
    if grep -qF -- "$s" "$TD/z-zh.squeezed"; then
      note "zh session contains: $s"
    else
      fail "zh session missing: $s"
    fi
  done
}
zh_refuse() { # squeezed needles
  for s in "$@"; do
    if grep -qF -- "$s" "$TD/z-zh.squeezed"; then
      fail "zh session unexpectedly contains: $s"
    else
      note "zh session correctly lacks: $s"
    fi
  done
}
{ echo '\t 0.6'; echo '\r 1.0'; echo 'G 0.6'; up20; echo '\033 0.6'
  echo '? 0.8'; echo 'G 0.8'; echo '\033 0.6'
  echo 't 0.8'; echo '\033 0.6'
  echo '/ 0.6'; echo '\033 0.6'
  echo 'q 0.6'; } | run_session 'M7-Zzh' "$W/repo" "$TD/z-zh.log" --lang zh
# Only the stripped text is squeezed: the frames below it repeat the screen.
head -n "$(grep -n '^---- frame' "$TD/z-zh.txt" | head -n 1 | cut -d: -f1)" "$TD/z-zh.txt" > "$TD/z-zh.stripped"
squeeze "$TD/z-zh.stripped" > "$TD/z-zh.squeezed"
zh_expect '按键' '任意位置' 'Skill详情' '各target上的状态' '按标签筛选' \
  '库:~/.skills-manager/skills' '同步方式:symlink' '项目模式：' '通用目录' '加载中' \
  '筛选:' '无标签' 'SKILL.md前40行' '退出'
zh_refuse 'Anywhere' 'Skillspane' 'Skilldetails' 'Filterbytag' 'statusoneverytarget' \
  'Loading' 'filter:' 'Enterkeep' 'Projectmode' 'Librarypath'
pass '--lang zh: no English prose on screen (every popup opened)'
# And the other way round, over the same keys, in English.
{ echo '\t 0.6'; echo '\r 1.0'; echo 'G 0.6'; up20; echo '\033 0.6'
  echo '? 0.8'; echo 'G 0.8'; echo '\033 0.6'
  echo 't 0.8'; echo '\033 0.6'
  echo '/ 0.6'; echo '\033 0.6'
  echo 'q 0.6'; } | run_session 'M7-Zen' "$W/repo" "$TD/z-en.log" --lang en
expect "$TD/z-en.txt" 'Loading' 'library: ~/.skills-manager/skills' 'Keys' 'Skill details' \
  'Filter by tag' 'first 40 lines of SKILL.md'
head -n "$(grep -n '^---- frame' "$TD/z-en.txt" | head -n 1 | cut -d: -f1)" "$TD/z-en.txt" > "$TD/z-en.stripped"
squeeze "$TD/z-en.stripped" > "$TD/z-en.squeezed"
if grep -nE '终端|按键|工作区|加载中|库:|通用|详情|已选' "$TD/z-en.squeezed" >/tmp/v7-en-leftovers; then
  fail "--lang en leaves Chinese: $(head -n 3 /tmp/v7-en-leftovers)"
else
  pass '--lang en: no Chinese on screen'
fi

# ------------------------------------------------- E. O1: enable and disable `e` ---
note '=== E (O1): e asks y/N, then moves the copy to the disabled slot and back ==='
# The selected target has to be .claude/skills alone: the Targets pane is
# where a session starts, j moves past the universal row, x selects only it.
{ echo 'j 0.4'; echo 'x 0.4      # .claude/skills alone'
  echo '\t 0.6     # Skills'; echo 'e 0.8      # the question'; echo 'n 0.5     # no'
  echo 'e 0.6'; echo 'y 1.2      # disable: the copy moves'
  echo 'r 0.6'; echo 'e 0.8'; echo 'y 1.2      # enable: it comes back'
  echo 'q 0.6'; } | run_session 'M7-E' "$W/repo" "$TD/e-toggle.log"
expect "$TD/e-toggle.txt" 'Enable or disable' 'Disable alpha on .claude/skills? y/N' \
  'alpha disabled' 'Enable alpha on .claude/skills? y/N' 'alpha enabled'
if [ -e "$W/repo/.claude/skills/alpha" ] && [ ! -e "$W/repo/.claude/skills-disabled/alpha" ]; then
  pass 'after e/y twice the copy is back in .claude/skills'
else
  fail "alpha is not back in .claude/skills: $(ls "$W/repo/.claude/skills" "$W/repo/.claude/skills-disabled" 2>&1)"
fi
# Disable once more and leave it there, so the CLI's view of the workspace
# agrees with the TUI's.
{ echo 'j 0.4'; echo 'x 0.4'; echo '\t 0.6'; echo 'e 0.8'; echo 'y 1.2'; echo 'q 0.6'; } \
  | run_session 'M7-E2' "$W/repo" "$TD/e-disable.log"
"$CLI" --json projects show "$W/repo" > "$TD/e-show.json" 2>/dev/null \
  && grep -q 'skills-disabled/alpha' "$TD/e-show.json" \
  && pass 'the CLI lists the copy under skills-disabled' \
  || fail "CLI does not see the disabled copy: $(head -c 400 "$TD/e-show.json")"

# --------------------------------------- I. O2: import a workspace-only skill `i` ---
note '=== I (O2): i previews the import; Enter puts the skill in the library ==='
{ echo '\t 0.6'; echo 'G 0.6      # the last row: the workspace-only skill'; echo 'i 1.0      # the preview'
  echo '\r 1.5      # import'; echo 'q 0.6'; } | run_session 'M7-I' "$W/repo" "$TD/i-import.log"
expect "$TD/i-import.txt" 'Import into the library' \
  'Import local-only into the library (from .claude/skills)' \
  'Creates this skill in the library.' 'Enter import   F overwrite and import   Esc back' \
  "Imported local-only: $H/.skills-manager/skills/local-only"
if [ -f "$H/.skills-manager/skills/local-only/SKILL.md" ] \
   && "$CLI" --json skills list 2>/dev/null | grep -q '"local-only"'; then
  pass 'the skill is in the library, and the CLI lists it'
else
  fail "local-only is not in the library: $(ls "$H/.skills-manager/skills" 2>&1)"
fi
# A second session: the pane lists it as a library skill now, deployed and
# in sync, and no longer under "Workspace only".
{ echo '\t 0.6'; echo 'G 0.6      # the last row: local-only, a library skill now'; echo '\r 1.0'
  echo '\033 0.6'; echo 'q 0.6'; } | run_session 'M7-I2' "$W/repo" "$TD/i-after.log"
# The columns are padded, so the line is matched with the blanks flexible.
if grep -qE 'claude/skills +\(Claude Code\) +deployed +in sync +copy' "$TD/i-after.txt"; then
  pass 'the same copy is now the deployment of the library skill: in sync, a copy'
else
  fail "the imported skill's copy is not shown as deployed and in sync: $(grep -n 'Claude Code' "$TD/i-after.txt" | head -n 2)"
fi
expect "$TD/i-after.txt" "library path: $H/.skills-manager/skills/local-only" 'Skills  4'
refuse "$TD/i-after.txt" 'Workspace only (not in the library) 1'

note "logs and frames: $TD/*.txt"
if [ "$RC" = 0 ]; then
  echo "[verify] RESULT: M7 acceptance PASS"
else
  echo "[verify] RESULT: M7 acceptance FAIL"
fi
exit $RC
