#!/bin/sh
# One-off M4 + M5 acceptance verification for the sk-tui review branch.
# Follows scripts/ci-verify-m3.sh (commit 3436b33): the TUI is driven through
# a pty so the "manual" acceptance items run reproducibly, and every session
# is captured (the raw .log files double as the recordings the PR wants).
#
# Run:  sh scripts/ci-verify-m4-m5.sh     (repo root, any POSIX sh; Linux)
# Works locally and inside the CNB pipeline. Everything happens under an
# isolated HOME; the real ~/.skills-manager is never touched. LANG is forced
# to C.UTF-8 so the UI strings asserted below are the English ones.
#
# Sections:
#   A. cargo build; clippy warnings in src/bin/sk-tui must be zero; the M4
#      static rule: no fs write/remove/create_dir outside #[cfg(test)]
#   B. fixture (isolated HOME): a git repo, ~/.claude so Claude Code counts
#      as installed, one custom project agent (.b/skills) so M5 has two
#      targets, three library skills, preset "webdev" = alpha + beta
#   C. M4: session 1 — register interactively, tick alpha+beta, `a`, Enter
#      -> symlink check + `projects show` cross-check            -> M4 #2a
#   D. M4: session 2 — remembered target, remove alpha, Enter
#      -> disk + `projects show` cross-check                     -> M4 #2b
#   E. M4 guards: E1 quit-with-pending confirmation, E2 `c` clear,
#      E3 blocked preview (conflict; Enter inert; `s` skips),
#      E4 unsafe removal second confirmation (Esc backs out),
#      E5 `F` forces the removal
#   F. M5 gate: the sections below only run once the backend has
#      `preset_preview` (grep on the source). Until M5 lands they SKIP.
#   G. M5: deploy preset "webdev" to two targets (`p` + `d`), verify both
#      directories, `projects show`, preset membership            -> M5 #2a
#   H. M5: undeploy (`p` + `u`): only gamma, the non-preset skill,
#      remains; membership unchanged                              -> M5 #2b
#   I. M5 guard: a pending changeset refuses the preset operation
#      (no preview opens, nothing written)                       -> M5 R5
#
# `cargo test` and the three-platform CI are part of the acceptance but run
# in the normal pipeline, not here.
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
# replaced with a space and runs of spaces squeezed: 'Changes[15;35Hare'
# becomes 'Changes are'. Deleting the sequences instead would glue words
# together and break every multi-word assertion.
strip() {
  sed -e "s/${ESC}\[[0-9;?]*[A-Za-z]/ /g" \
      -e "s/${ESC}[()][A-B0]/ /g" \
      -e "s/${ESC}[78]/ /g" \
      -e 's/\r//g' "$1" | tr -s ' '
}

# ---------------------------------------------------------------- A. build ---
note '=== A: cargo build + clippy + static fs rule ==='
if cargo build --locked --manifest-path src-tauri/Cargo.toml \
     --bin sk-tui --bin skills-manager-cli 2>/tmp/v45-build.log; then
  note 'build ok'
else
  fail 'cargo build failed'; tail -n 20 /tmp/v45-build.log; exit 1
fi
CLI="$PWD/src-tauri/target/debug/skills-manager-cli"
SKTUI="$PWD/src-tauri/target/debug/sk-tui"

( cd src-tauri && cargo clippy --locked --bin sk-tui 2>&1 ) > /tmp/v45-clippy.log || true
strip /tmp/v45-clippy.log > /tmp/v45-clippy.txt
SK=$(grep -cE '\-\-> src/bin/sk-tui/' /tmp/v45-clippy.txt || true)
note "clippy: total warning lines $(grep -c '^warning' /tmp/v45-clippy.txt || true); in sk-tui: ${SK:-0}"
if [ "${SK:-0}" = '0' ]; then
  pass 'M4: clippy, zero warnings located in src/bin/sk-tui'
else
  fail "M4: clippy, $SK warning locations in src/bin/sk-tui"
fi

# M4 hard rule: sk-tui itself never writes/deletes files. Every
# fs::remove / fs::write / create_dir hit must live inside #[cfg(test)].
FSGREP='fs::remove\|fs::write\|create_dir'
FSBAD=0
for f in $(grep -rl "$FSGREP" src-tauri/src/bin/sk-tui 2>/dev/null); do
  TLINE=$(grep -n '#\[cfg(test)\]' "$f" | head -n 1 | cut -d: -f1)
  for m in $(grep -n "$FSGREP" "$f" | cut -d: -f1); do
    if [ -z "$TLINE" ] || [ "$m" -lt "$TLINE" ]; then
      fail "M4: fs write outside tests: $f:$m"
      FSBAD=1
    fi
  done
done
[ "$FSBAD" = 0 ] && pass 'M4: no fs::remove/fs::write/create_dir outside test modules'

# -------------------------------------------------------------- B. fixture ---
note '=== B: fixture (isolated HOME) ==='
TD=$(mktemp -d /tmp/sk-tui-m45.XXXXXX); W="$TD/world"; H="$TD/home"
export HOME="$H"
ROWS=34; COLS=160      # must match the `stty` line in run_session
mkdir -p "$H" "$H/.claude" "$W/repo" "$W/fx/alpha" "$W/fx/beta" "$W/fx/gamma" \
         "$H/agents/b"
printf -- '---\nname: alpha\ndescription: a\n---\n# alpha\n' > "$W/fx/alpha/SKILL.md"
printf -- '---\nname: beta\ndescription: b\n---\n# beta\n'  > "$W/fx/beta/SKILL.md"
printf -- '---\nname: gamma\ndescription: g\n---\n# gamma\n' > "$W/fx/gamma/SKILL.md"
git config --file "$H/.gitconfig" user.name m45-verify
git config --file "$H/.gitconfig" user.email m45@example.invalid
git -C "$W/repo" init -q

FXFAIL=0
"$CLI" --json agents add-custom proj_b --path "$H/agents/b" \
  --project-path .b/skills >/dev/null 2>&1 || { fail 'fixture: agents add-custom proj_b'; FXFAIL=1; }
for s in alpha beta gamma; do
  "$CLI" --json skills install "$W/fx/$s" --local >/dev/null 2>&1 \
    || { fail "fixture: skills install $s"; FXFAIL=1; }
done
"$CLI" --json presets create webdev >/dev/null 2>&1 \
  || { fail 'fixture: presets create webdev'; FXFAIL=1; }
"$CLI" --json presets add-skill webdev alpha beta >/dev/null 2>&1 \
  || { fail 'fixture: presets add-skill webdev alpha beta'; FXFAIL=1; }
if [ "$FXFAIL" = 0 ]; then
  note 'fixture ready (repo left unregistered: session C registers it)'
else
  fail 'fixture incomplete'; exit 1
fi

# One TUI session: keys on stdin, one per line, "<KEY> <delay>  # comment".
# KEY uses printf %b escapes: \t Tab, \r Enter (raw mode maps \r, not \n),
# \033 Esc, SP the space bar. Gaps let each frame settle. 160 columns so
# the footer with its pending counts is never truncated.
run_session() { # $1 label  $2 dir  $3 logfile (the session goes to the log)
  label=$1; dir=$2; log=$3
  sed 's/#.*//' | while IFS=' ' read -r k d; do
    [ -n "$k" ] || continue
    [ "$k" = SP ] && k=' '
    printf '%b' "$k"; sleep "${d:-0.5}"
  done | timeout 120 script -qec \
    "stty rows $ROWS cols $COLS; cd '$dir' && exec '$SKTUI'" "$log" >/dev/null 2>&1
  ec=$?
  if [ "$ec" = 0 ]; then
    pass "$label: session exited 0"
  else
    fail "$label: session exit code $ec"
  fi
  strip "$log" > "${log%.log}.txt"
  dump_frames "$log" >> "${log%.log}.txt" 2>/dev/null || true
}

# ratatui redraws diffs: cells that already hold the wanted character are
# skipped, so those characters never reach the log and no sed can recover
# them (the first run glued words like 'F fo c delete'). This instead
# simulates the screen buffer and appends a dump of every completed frame
# (ratatui hides the cursor once per frame), which is always the full,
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

# --------------------------------- C. M4 session 1: register + deploy 2 ------
note '=== C: M4 session 1 — register, deploy alpha+beta, execute ==='
run_session 'M4-C' "$W/repo" "$TD/c-register.log" <<'KEYS'
1\n 2.5     # answer the registration prompt
x 0.8       # only .claude/skills selected
\t 0.6      # focus Skills
SP 0.6      # alpha -> +1
j 0.4
SP 0.6      # beta  -> +2
a 1.5       # preview (dry run)
\r 1.5      # execute -> Working -> Result
\r 0.6      # dismiss the result popup
q 0.6
KEYS
expect "$TD/c-register.txt" \
  'This directory is not a skills-manager workspace yet:' \
  'workspace' 'sync mode' 'Plan preview' '+ alpha' '+ beta' '[link]' \
  'Enter execute' 'pending +2' 'Working' 'Done'
refuse "$TD/c-register.txt" 'conflict' 'Confirm removal'

CENTRAL_A=$(readlink -f "$H/.skills-manager/skills/alpha" 2>/dev/null || true)
LA=$(readlink -f "$W/repo/.claude/skills/alpha" 2>/dev/null || true)
LB=$(readlink -f "$W/repo/.claude/skills/beta" 2>/dev/null || true)
if [ -n "$LA" ] && [ "$LA" = "$CENTRAL_A" ] && [ -n "$LB" ] \
   && [ "$LB" = "$(readlink -f "$H/.skills-manager/skills/beta" 2>/dev/null)" ]; then
  pass 'M4: .claude/skills/{alpha,beta} are symlinks into the library'
else
  fail "M4: expected library symlinks, got alpha='$LA' beta='$LB'"
fi
SHOW_C=$("$CLI" --json projects show "$W/repo")
for s in alpha beta; do
  case $SHOW_C in
    *$s*) pass "M4: projects show lists $s after deploy" ;;
    *) fail "M4: projects show missing $s after deploy" ;;
  esac
done
case $SHOW_C in
  *gamma*) fail 'M4: gamma deployed although never ticked' ;;
  *) pass 'M4: gamma not deployed (correct)' ;;
esac

# ------------------------------------ D. M4 session 2: remembered + remove ----
note '=== D: M4 session 2 — remembered target, remove alpha ==='
run_session 'M4-D' "$W/repo" "$TD/d-remove.log" <<'KEYS'
\t 0.8      # focus Skills (alpha is row 0)
SP 0.6      # alpha -> −1 (deployed, so this is a removal)
a 1.5       # preview
\r 1.5      # in-sync copy: no second confirmation, straight to execution
\r 0.6      # dismiss the result popup
q 0.6
KEYS
expect "$TD/d-remove.txt" 'workspace' 'pending +0 −1' 'Plan preview' \
  '− alpha' 'Done'
refuse "$TD/d-remove.txt" 'Confirm removal'

if [ -e "$W/repo/.claude/skills/alpha" ] || [ -L "$W/repo/.claude/skills/alpha" ]; then
  fail 'M4: alpha still present after the removal session'
else
  pass 'M4: alpha removed from .claude/skills'
fi
if [ -e "$W/repo/.claude/skills/beta" ]; then
  pass 'M4: beta still deployed'
else
  fail 'M4: beta disappeared unexpectedly'
fi
SHOW_D=$("$CLI" --json projects show "$W/repo")
case $SHOW_D in
  *alpha*) fail 'M4: projects show still lists alpha' ;;
  *) pass 'M4: projects show no alpha after removal' ;;
esac
case $SHOW_D in
  *beta*) pass 'M4: projects show still lists beta' ;;
  *) fail 'M4: projects show lost beta' ;;
esac

# ------------------------------------------------ E. M4 guard behaviours ------
note '=== E1: quit with pending changes asks first ==='
run_session 'M4-E1' "$W/repo" "$TD/e1-quit.log" <<'KEYS'
\t 0.8
SP 0.6      # alpha -> +1 pending
q 0.6       # quit -> confirmation dialog
n 0.6       # answer N: back to the UI, still running
q 0.6
y 0.6       # answer y: quit
KEYS
expect "$TD/e1-quit.txt" 'Changes are pending — quit anyway? y/N' 'pending +1'
if [ -e "$W/repo/.claude/skills/alpha" ]; then
  fail 'E1: alpha written despite never executing'
else
  pass 'E1: nothing written (alpha absent)'
fi

note '=== E2: c clears the changeset ==='
run_session 'M4-E2' "$W/repo" "$TD/e2-clear.log" <<'KEYS'
\t 0.8
SP 0.6      # alpha -> +1
c 0.6       # clear
q 0.6       # quit directly: the changeset is empty again
KEYS
expect "$TD/e2-clear.txt" 'pending +1' 'Pending changes cleared'
if [ -e "$W/repo/.claude/skills/alpha" ]; then
  fail 'E2: alpha written'
else
  pass 'E2: nothing written'
fi

note '=== E3: blocked preview — conflict, Enter inert, s skips ==='
mkdir -p "$W/repo/.claude/skills/alpha"
echo "not ours" > "$W/repo/.claude/skills/alpha/note.txt"
run_session 'M4-E3' "$W/repo" "$TD/e3-conflict.log" <<'KEYS'
\t 0.8
SP 0.6      # alpha -> +1, but the target path is occupied
a 1.5       # preview: blocked
\r 0.6      # Enter must NOT execute a blocked plan (no 'Done' below)
s 0.8       # skip blocked targets -> nothing left to execute
\033 0.6    # Esc: back out of the preview
q 0.6
y 0.6       # quit with the pending item
KEYS
# The status messages for Enter/s land on the status line, which the open
# preview popup covers, so they cannot be asserted from the capture; the
# inert Enter is proven by 'Done' being absent and note.txt untouched.
expect "$TD/e3-conflict.txt" 'Plan preview' 'conflict' \
  'target(s) have conflicts'
refuse "$TD/e3-conflict.txt" 'Done'
if [ -f "$W/repo/.claude/skills/alpha/note.txt" ]; then
  pass 'E3: the unrelated directory was left untouched'
else
  fail 'E3: the unrelated directory was modified'
fi
rm -rf "$W/repo/.claude/skills/alpha"

note '=== E4: unsafe removal asks again; Esc backs out ==='
rm -f "$W/repo/.claude/skills/beta"
mkdir "$W/repo/.claude/skills/beta"
printf -- '---\nname: beta\n---\n# edited locally\n' > "$W/repo/.claude/skills/beta/SKILL.md"
run_session 'M4-E4' "$W/repo" "$TD/e4-force-esc.log" <<'KEYS'
\t 0.8
j 0.4       # beta is row 1 (alpha was removed in session D)
SP 0.6      # beta (edited copy) -> −1
a 1.5       # preview flags the copy as unsafe
\r 0.8      # Enter -> second confirmation
\033 0.6    # Esc: back to the preview
\033 0.6    # Esc: close the preview
q 0.6
y 0.6
KEYS
expect "$TD/e4-force-esc.txt" '− beta' 'Confirm removal' 'F force delete' \
  'These copies hold content the library does not have'
if grep -q 'edited locally' "$W/repo/.claude/skills/beta/SKILL.md" 2>/dev/null; then
  pass 'E4: the edited copy survived (Esc backed out)'
else
  fail 'E4: the edited copy was deleted after Esc'
fi

note '=== E5: F forces the unsafe removal ==='
run_session 'M4-E5' "$W/repo" "$TD/e5-force-f.log" <<'KEYS'
\t 0.8
j 0.4       # beta is row 1
SP 0.6      # beta -> −1
a 1.5
\r 0.8      # Enter -> second confirmation
F 1.5       # force delete
\r 0.6      # dismiss the result popup
q 0.6
KEYS
expect "$TD/e5-force-f.txt" 'Confirm removal' 'Done'
if [ -e "$W/repo/.claude/skills/beta" ]; then
  fail 'E5: the forced copy is still there'
else
  pass 'E5: the forced copy was removed'
fi
SHOW_E=$("$CLI" --json projects show "$W/repo")
case $SHOW_E in
  *beta*) fail 'E5: projects show still lists beta' ;;
  *) pass 'E5: projects show consistent after the force removal' ;;
esac

# ----------------------------------------------------- F. M5 availability ----
note '=== F: M5 gate ==='
if grep -q 'preset_preview' src-tauri/src/bin/sk-tui/backend/mod.rs; then
  M5=yes
  pass 'M5: backend has preset_preview; running the M5 sections'
else
  M5=no
  skip 'M5: preset_preview not implemented yet — G/H/I skipped; rerun after M5 lands'
fi

if [ "$M5" = yes ]; then
  note '=== F2: pre-deploy gamma (not in the preset) to both targets ==='
  if "$CLI" --json projects deploy "$W/repo" gamma \
       --agent claude_code --agent proj_b >/dev/null 2>&1; then
    pass 'F2: gamma deployed to both targets'
  else
    fail 'F2: projects deploy gamma failed'
  fi

  note '=== G: M5 — deploy preset webdev to two targets ==='
  run_session 'M5-G' "$W/repo" "$TD/g-preset-deploy.log" <<'KEYS'
j 0.6       # cursor to .b/skills (row 1)
SP 0.6      # select it too; .claude/skills came back remembered
p 0.8       # focus the Presets pane
j 0.4       # the store's empty "Default" preset is listed first; webdev is row 1
d 1.5       # deploy the preset -> preview
\r 1.8      # execute
\r 0.6      # dismiss the result popup
q 0.6
KEYS
  expect "$TD/g-preset-deploy.txt" 'Plan preview' '+ alpha' '+ beta' \
    '.claude/skills' '.b/skills' 'Done'
  for d in .claude .b; do
    for s in alpha beta gamma; do
      if [ -e "$W/repo/$d/skills/$s" ]; then
        pass "M5: $d/skills/$s present after the preset deploy"
      else
        fail "M5: $d/skills/$s missing after the preset deploy"
      fi
    done
  done
  SHOW_G=$("$CLI" --json projects show "$W/repo" | python3 -c 'import json,sys; d=json.load(sys.stdin); print(sorted((s["agent"], s["name"]) for s in d["skills"]))' 2>/dev/null || true)
  # one row per agent directory: gamma was pre-deployed to both targets
  if [ "${SHOW_G:-}" = "[('claude_code', 'alpha'), ('claude_code', 'beta'), ('claude_code', 'gamma'), ('proj_b', 'alpha'), ('proj_b', 'beta'), ('proj_b', 'gamma')]" ]; then
    pass 'M5: projects show lists the preset skills and gamma under both targets'
  else
    fail "M5: projects show skills are ${SHOW_G:-<unparsed>}"
  fi
  MEM_G=$("$CLI" --json skills list --preset webdev | python3 -c 'import json,sys; print(sorted(s["name"] for s in json.load(sys.stdin)))' 2>/dev/null || true)
  if [ "${MEM_G:-}" = "['alpha', 'beta']" ]; then
    pass 'M5: preset membership unchanged after deploy'
  else
    fail "M5: preset membership is ${MEM_G:-<unparsed>}"
  fi

  note '=== H: M5 — undeploy the preset; only gamma remains ==='
  run_session 'M5-H' "$W/repo" "$TD/h-preset-undeploy.log" <<'KEYS'
p 0.8       # focus the Presets pane (both targets still remembered)
j 0.4       # webdev is row 1, below the empty "Default"
u 1.5       # undeploy -> preview
\r 1.8      # execute
\r 0.6      # dismiss the result popup
q 0.6
KEYS
  expect "$TD/h-preset-undeploy.txt" 'Plan preview' '− alpha' '− beta' 'Done'
  for d in .claude .b; do
    for s in alpha beta; do
      if [ -e "$W/repo/$d/skills/$s" ]; then
        fail "M5: $d/skills/$s still present after the preset undeploy"
      else
        pass "M5: $d/skills/$s gone after the preset undeploy"
      fi
    done
    if [ -e "$W/repo/$d/skills/gamma" ]; then
      pass "M5: $d/skills/gamma kept (not in the preset)"
    else
      fail "M5: $d/skills/gamma was removed although not in the preset"
    fi
  done
  MEM_H=$("$CLI" --json skills list --preset webdev | python3 -c 'import json,sys; print(sorted(s["name"] for s in json.load(sys.stdin)))' 2>/dev/null || true)
  if [ "${MEM_H:-}" = "['alpha', 'beta']" ]; then
    pass 'M5: preset membership unchanged after undeploy'
  else
    fail "M5: preset membership is ${MEM_H:-<unparsed>}"
  fi
  SHOW_H=$("$CLI" --json projects show "$W/repo" | python3 -c 'import json,sys; d=json.load(sys.stdin); print(sorted((s["agent"], s["name"]) for s in d["skills"]))' 2>/dev/null || true)
  if [ "${SHOW_H:-}" = "[('claude_code', 'gamma'), ('proj_b', 'gamma')]" ]; then
    pass 'M5: projects show lists only gamma under both targets after the undeploy'
  else
    fail "M5: projects show skills are ${SHOW_H:-<unparsed>}"
  fi

  note '=== I: M5 guard — a pending changeset refuses the preset operation ==='
  run_session 'M5-I' "$W/repo" "$TD/i-guard.log" <<'KEYS'
\t 0.8
SP 0.6      # alpha -> +1 pending
p 0.8       # focus the Presets pane
j 0.4       # webdev is row 1 (the pending-changes guard, not the empty-preset one)
d 1.0       # deploy must be refused: changes are pending
q 0.6
y 0.6
KEYS
  refuse "$TD/i-guard.txt" 'Plan preview'
  if [ -e "$W/repo/.claude/skills/alpha" ]; then
    fail 'I: preset deploy wrote despite the guard'
  else
    pass 'I: nothing written (the guard refused the preset operation)'
  fi
fi

# ----------------------------------------------------------------- summary ---
echo
note "session logs kept under $TD (raw .log = the recordings for the PR)"
if [ "$RC" = 0 ]; then
  if [ "${M5:-no}" = no ]; then
    echo '[verify] RESULT: M4 acceptance PASS; M5 sections skipped (not implemented)'
  else
    echo '[verify] RESULT: M4 + M5 acceptance PASS'
  fi
else
  echo '[verify] RESULT: FAILURES above'
fi
exit "$RC"
