#!/bin/sh
# One-off M6 acceptance verification for the sk-tui review branch, in the
# shape of scripts/ci-verify-m4-m5.sh: the TUI is driven through a pty so the
# "manual" acceptance items run reproducibly, and every session is captured.
#
# Run:  sh scripts/ci-verify-m6.sh     (repo root, any POSIX sh; Linux)
# Everything happens under an isolated HOME where none of the agents that
# read `.agents/skills` is installed (no ~/.cline, ~/.warp, ~/.gemini, ~/.gitlab),
# which is the machine the M6 acceptance asks for. LANG is forced to C.UTF-8 so
# the UI strings asserted below are the English ones.
#
# Sections:
#   A. cargo build; the M4 static rule (no fs write/remove/create_dir in
#      src/bin/sk-tui outside its tests)
#   B. fixture (isolated HOME): a git repo, ~/.claude so Claude Code counts as
#      installed, ~/.codex so Codex does (it reads ~/.agents/skills as an extra
#      directory: the reader of section G2), one custom project agent, and
#      the library skill alpha
#   P. project mode: `.agents/skills` is listed first, starred, selectable
#      although no reader is detected; deploy alpha into it through the TUI
#      (preview carries the #653 note) -> <repo>/.agents/skills/alpha exists;
#      the same deploy through the CLI still says "Agent is not installed"
#   G1. global mode without an owner: the row cannot be selected and says
#      which agents it needs; Space on it says the same
#   G2. global mode with Cline and Warp pointed at ~/.agents/skills (a path
#      override): listed first, selectable, "also read by: Codex"; alpha is
#      put in ~/.agents/skills while Codex has it in ~/.codex/skills -> the
#      preview warns, `D` drops Codex's copy from the plan, Enter runs it
set -u
cd "$(dirname "$0")/.." || exit 1
export GIT_CONFIG_NOSYSTEM=1
export LANG=C.UTF-8
export TERM="${TERM:-xterm-256color}"

RC=0
pass() { echo "[verify] PASS: $*"; }
fail() { echo "[verify] FAIL: $*"; RC=1; }
note() { echo "[verify] $*"; }
skip() { echo "[verify] SKIP: $*"; }

ESC=$(printf '\033')
# The renderer jumps the cursor between words, so each escape sequence is
# replaced with a space and runs of spaces squeezed (as in ci-verify-m4-m5.sh).
strip() {
  sed -e "s/${ESC}\[[0-9;?]*[A-Za-z]/ /g" \
      -e "s/${ESC}[()][A-B0]/ /g" \
      -e "s/${ESC}[78]/ /g" \
      -e 's/\r//g' "$1" | tr -s ' '
}

# ---------------------------------------------------------------- A. build ---
note '=== A: cargo build + static fs rule ==='
if cargo build --locked --manifest-path src-tauri/Cargo.toml \
     --bin sk-tui --bin skills-manager-cli 2>/tmp/v6-build.log; then
  note 'build ok'
else
  fail 'cargo build failed'; tail -n 20 /tmp/v6-build.log; exit 1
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

# -------------------------------------------------------------- B. fixture ---
note '=== B: fixture (isolated HOME, no reader of .agents/skills installed) ==='
TD=$(mktemp -d /tmp/sk-tui-m6.XXXXXX); W="$TD/world"; H="$TD/home"
export HOME="$H"
ROWS=34; COLS=160      # must match the `stty` line in run_session
mkdir -p "$H" "$H/.claude" "$H/.codex" "$W/repo" "$W/fx/alpha" "$W/fx/beta" \
         "$H/agents/b"
printf -- '---\nname: alpha\ndescription: a\n---\n# alpha\n' > "$W/fx/alpha/SKILL.md"
printf -- '---\nname: beta\ndescription: b\n---\n# beta\n'  > "$W/fx/beta/SKILL.md"
git config --file "$H/.gitconfig" user.name m6-verify
git config --file "$H/.gitconfig" user.email m6@example.invalid
git -C "$W/repo" init -q

FXFAIL=0
"$CLI" --json agents add-custom proj_b --path "$H/agents/b" \
  --project-path .b/skills >/dev/null 2>&1 || { fail 'fixture: agents add-custom proj_b'; FXFAIL=1; }
for s in alpha beta; do
  "$CLI" --json skills install "$W/fx/$s" --local >/dev/null 2>&1 \
    || { fail "fixture: skills install $s"; FXFAIL=1; }
done
"$CLI" --json projects add "$W/repo" >/dev/null 2>&1 \
  || { fail 'fixture: projects add'; FXFAIL=1; }
# Codex's own copy of alpha: the duplicate of section G2.
"$CLI" --json skills deploy alpha --agent codex >/dev/null 2>&1 \
  || { fail 'fixture: skills deploy alpha --agent codex'; FXFAIL=1; }
for d in .cline .warp .gemini .gitlab; do
  [ -e "$H/$d" ] && { fail "fixture: $d exists in the isolated HOME"; FXFAIL=1; }
done
if [ "$FXFAIL" = 0 ]; then
  note "fixture ready (HOME=$H)"
else
  fail 'fixture incomplete'; exit 1
fi

# One TUI session: keys on stdin, one per line, "<KEY> <delay>  # comment".
# KEY uses printf %b escapes: \t Tab, \r Enter (raw mode maps \r, not \n),
# \033 Esc, SP the space bar. $4, when given, is appended to the sk-tui
# command line (`--global`).
run_session() { # $1 label  $2 dir  $3 logfile  [$4 sk-tui arguments]
  label=$1; dir=$2; log=$3; extra=${4:-}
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

# ratatui redraws diffs, so the raw log lacks every character a frame did not
# change. This simulates the screen buffer and appends a dump of every
# completed frame (ratatui hides the cursor once per frame): always the full,
# correct screen. Without python3 the sed text above is the fallback.
dump_frames() { # $1 raw log; ROWS/COLS must match the session's stty
  python3 - "$1" "$ROWS" "$COLS" <<'PY'
import re, sys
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
        if 0 <= r < rows and 0 <= c < cols:
            grid[r][c] = ch
        c += 1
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
# The first frame of a session that shows the Targets pane (the very first
# one only holds `script`'s start-up line). Line numbers are kept, so a test
# can ask which row comes before which.
# Only the frame dump is read (the stripped text above it holds a whole
# screen per line, past mawk's sprintf limit), and the frame's lines are
# numbered in sequence so `listed_before` can compare them.
first_frame() { # $1 = frames log
  awk '/^---- frame/ { if (keep) exit; inf=1; buf=""; n=0; keep=0; next }
       inf { n++; buf = buf sprintf("%5d  %s\n", n, $0); if (index($0, "Targets (")) keep=1 }
       END { if (keep) printf "%s", buf }' "$1"
}
# Is the row of $2 listed before the row of $3 in the frame $1?
listed_before() { # $1 = frame, $2 = earlier row, $3 = later row
  a=$(grep -F -- "$2" "$1" | head -n 1 | awk '{print $1}')
  b=$(grep -F -- "$3" "$1" | head -n 1 | awk '{print $1}')
  if [ -n "$a" ] && [ -n "$b" ] && [ "$a" -lt "$b" ]; then return 0; fi
  return 1
}

# ------------------------------------------- P. project mode: deploy anyway ---
note '=== P: project mode — .agents/skills selectable without a reader; deploy ==='
run_session 'M6-P' "$W/repo" "$TD/p-project.log" <<'KEYS'
x 0.8       # only the first row: the universal directory
\t 0.6      # focus Skills
SP 0.6      # alpha -> +1
a 1.5       # preview (dry run)
\r 1.5      # execute -> Working -> Result
\r 0.6      # dismiss the result popup
q 0.6
KEYS
# At 160 columns the Targets pane is 48 wide: the note is broken over two lines.
expect "$TD/p-project.txt" \
  '★ .agents/skills (universal)' \
  'No reader agent detected; deploying' \
  'still works' \
  '▸ [ ] ★ .agents/skills' \
  'Antigravity / Cline / Warp / GitLab Duo' \
  '+ alpha' \
  '.agents/skills/alpha' \
  '[link]' \
  'Antigravity does not load links that point outside the workspace (#653).' \
  '(they will then be copied).' \
  'Done  +1  −0'
refuse "$TD/p-project.txt" '.agents/skills (universal)  not installed'
# The first frame: the universal row leads the pane, with the cursor on it,
# and nothing else is starred.
FIRST=$(first_frame "$TD/p-project.txt"); printf '%s\n' "$FIRST" > "$TD/p-first-frame.txt"
if printf '%s\n' "$FIRST" | grep -qF '▸ [ ] ★ .agents/skills (universal)'; then
  pass 'P: the universal row is first, starred and under the cursor'
else
  fail 'P: the universal row is not first / starred in the first frame'
fi
if listed_before "$TD/p-first-frame.txt" '.agents/skills (universal)' '.claude/skills' \
   && listed_before "$TD/p-first-frame.txt" '.agents/skills (universal)' '.b/skills'; then
  pass 'P: it is listed ahead of the usable .claude/skills and .b/skills'
else
  fail 'P: the universal row is not listed ahead of the other usable rows'
fi
STARS=$(printf '%s\n' "$FIRST" | grep -c '★')
if [ "$STARS" = 1 ]; then
  pass 'P: exactly one row is starred'
else
  fail "P: $STARS starred rows in the first frame"
fi
if [ -L "$W/repo/.agents/skills/alpha" ]; then
  pass "P: <repo>/.agents/skills/alpha is a link (to $(readlink "$W/repo/.agents/skills/alpha"))"
else
  fail "P: <repo>/.agents/skills/alpha is not a link: $(ls -la "$W/repo/.agents/skills" 2>&1)"
fi
if "$CLI" --json projects show "$W/repo" 2>/dev/null | grep -q 'agents/skills/alpha\|"alpha"'; then
  pass 'P: `projects show` lists alpha under the workspace'
else
  fail 'P: `projects show` does not list alpha'
fi
OUT=$("$CLI" --json projects deploy "$W/repo" beta --agent cline 2>&1 || true)
case "$OUT" in
  *"Agent is not installed: cline"*) pass 'P: the CLI still refuses (.agents/skills with no reader installed)';;
  *) fail "P: the CLI did not refuse as before: $OUT";;
esac
[ -e "$W/repo/.agents/skills/beta" ] && fail 'P: the CLI wrote beta despite refusing' \
  || pass 'P: the CLI refusal wrote nothing'

# --------------------------------- G1. global mode: no owner, not selectable ---
note '=== G1: global mode — no Cline or Warp: the row says what it needs ==='
run_session 'M6-G1' "$W" "$TD/g1-global.log" --global <<'KEYS'
j 0.4      # ~/.codex/skills
j 0.4      # ~/agents/b
j 0.5      # ★ ~/.agents/skills: first of the rows that cannot be used
SP 0.8     # refused; the status line says why
q 0.6
KEYS
# On the row the reason is broken over two lines (the pane is 48 wide); the
# status line has it whole.
expect "$TD/g1-global.txt" \
  '★ ~/.agents/skills (universal)' \
  'Cline/Warp' \
  'The global ~/.agents/skills needs Cline' \
  'or Warp installed and enabled' \
  'The global ~/.agents/skills needs Cline or Warp installed and enabled'
refuse "$TD/g1-global.txt" '[x] ★ ~/.agents/skills' 'also read by'
FIRST=$(first_frame "$TD/g1-global.txt"); printf '%s\n' "$FIRST" > "$TD/g1-first-frame.txt"
if grep -qF '▸ ·   ★ ~/.agents/skills (universal)' "$TD/g1-global.txt"; then
  pass 'G1: the cursor reaches the row, marked unusable (·)'
else
  fail 'G1: the universal row is never under the cursor as unusable'
fi
# With Claude Code, Codex and the custom agent installed, the row comes after
# them and ahead of the other rows that cannot be used.
if listed_before "$TD/g1-first-frame.txt" '~/.claude/skills' '★ ~/.agents/skills (universal)' \
   && listed_before "$TD/g1-first-frame.txt" '~/.codex/skills' '★ ~/.agents/skills (universal)' \
   && listed_before "$TD/g1-first-frame.txt" '~/agents/b' '★ ~/.agents/skills (universal)' \
   && listed_before "$TD/g1-first-frame.txt" '★ ~/.agents/skills (universal)' '~/.cursor/skills'; then
  pass 'G1: listed after the usable rows, first among the unusable ones'
else
  fail 'G1: the universal row is not where it should be listed'
fi

# ------------------------- G2. global mode: owners installed; duplicate; `D` ---
note '=== G2: global mode — Cline and Warp own ~/.agents/skills; Codex reads it too ==='
DB=$(ls "$H"/.skills-manager/*.db 2>/dev/null | head -n 1)
[ -n "$DB" ] || { fail 'G2: no store under the isolated HOME'; DB=""; }
if [ -n "$DB" ]; then
  python3 - "$DB" "$H/.agents/skills" <<'PY'
import json, sqlite3, sys
db, shared = sys.argv[1], sys.argv[2]
conn = sqlite3.connect(db)
conn.execute("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)",
             ("custom_tool_paths", json.dumps({"cline": shared, "warp": shared})))
conn.commit()
PY
fi
run_session 'M6-G2' "$W" "$TD/g2-global.log" --global <<'KEYS'
x 0.8       # only the first row: ~/.agents/skills, now usable
\t 0.6      # focus Skills
SP 0.6      # alpha -> +1 (Codex already has it in ~/.codex/skills)
a 1.5       # preview: the duplicate warning, and the D key
D 1.5       # drop Codex's own copy from the plan -> preview made again
\r 1.5      # execute -> Working -> Result
\r 0.6      # dismiss
q 0.6
KEYS
expect "$TD/g2-global.txt" \
  '▸ [x] ★ ~/.agents/skills (universal)' \
  'also read by: Codex' \
  'Codex will load alpha from both ~/.codex/skills and ~/.agents/skills.' \
  'D drop duplicate copies' \
  '− alpha' 'home/.codex/skills/alpha' \
  '+ alpha' 'home/.agents/skills/alpha' \
  'Done  +1  −1'
refuse "$TD/g2-global.txt" 'needs Cline or Warp'
# The row itself is usable: no "not installed" on its line (other rows say
# it). Frame lines only: the stripped text above them holds a screen per line.
if awk '/^---- frame/{f=1} f' "$TD/g2-global.txt" | grep -F '★ ~/.agents/skills (universal)' \
   | grep -qF 'not installed'; then
  fail 'G2: the universal row says "not installed"'
else
  pass 'G2: the universal row does not say "not installed"'
fi
if [ -e "$H/.agents/skills/alpha" ]; then
  pass 'G2: ~/.agents/skills/alpha exists'
else
  fail 'G2: ~/.agents/skills/alpha is missing'
fi
if [ ! -e "$H/.codex/skills/alpha" ]; then
  pass "G2: Codex's own copy is gone (loaded from ~/.agents/skills alone)"
else
  fail 'G2: ~/.codex/skills/alpha still exists'
fi
# The deployment recorded both owners: the desktop app reads the same rows.
RECORDS=$("$CLI" --json skills list 2>/dev/null | python3 -c '
import json, sys
for skill in json.load(sys.stdin):
    if skill["name"] == "alpha":
        print(",".join(sorted(skill.get("deployed_to") or [])))
' 2>/dev/null)
if [ "$RECORDS" = "cline,warp" ]; then
  pass 'G2: the CLI reports alpha deployed to cline and warp'
else
  fail "G2: the CLI reports alpha deployed to '$RECORDS', expected cline,warp"
fi

# ----------------------------------------------------------------- summary ---
note "session logs kept under $TD (raw .log = the recordings for the PR)"
if [ "$RC" = 0 ]; then
  echo "[verify] RESULT: M6 acceptance PASS"
else
  echo "[verify] RESULT: M6 acceptance FAIL"
fi
exit "$RC"
