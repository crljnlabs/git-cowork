#!/bin/bash
# Builds the demo repository seen in git-cowork's docs/images/history.webp,
# so the Linux and the Mac app can be compared on the same data.
#
#   scripts/demo-repo.sh DIR
#
# Creates DIR/demo (main worktree, branch main), DIR/claude and DIR/codex
# (worktrees of claude/fix-login and codex/rate-limit, each with uncommitted
# changes) and DIR/origin.git (a local bare remote). Dates are relative to
# now, so the history reads "1h ago", "5h ago" like in the screenshot.
# Runs only inside DIR; refuses to touch an existing DIR/demo.
# Plain bash 3.2 and BSD tools too, so it runs on macOS as well.
set -euo pipefail
mkdir -p "${1:?usage: demo-repo.sh DIR}"
dir="$(cd "$1" && pwd -P)"
[ -e "$dir/demo" ] && { echo "$dir/demo exists" >&2; exit 1; }
now=$(date +%s)

export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
anna=("Anna Berg" "anna@example.com")
claude=("claude" "claude@example.com")
ben=("Ben Okafor" "ben@example.com")

repo="$dir/demo"
git init -q -b main "$repo"
git -C "$repo" config commit.gpgsign false
git -C "$repo" config tag.gpgsign false

# commit WHO MINUTES_AGO MESSAGE FILE CONTENT (WHO: anna, claude or ben)
commit() {
  local name email
  case $1 in
    anna) name="${anna[0]}" email="${anna[1]}" ;;
    claude) name="${claude[0]}" email="${claude[1]}" ;;
    ben) name="${ben[0]}" email="${ben[1]}" ;;
  esac
  local when=$((now - $2 * 60))
  printf '%s\n' "$5" >> "$repo/$4"
  git -C "$repo" add "$4"
  GIT_AUTHOR_NAME="$name" GIT_AUTHOR_EMAIL="$email" GIT_AUTHOR_DATE="@$when" \
  GIT_COMMITTER_NAME="$name" GIT_COMMITTER_EMAIL="$email" GIT_COMMITTER_DATE="@$when" \
    git -C "$repo" commit -q -m "$3"
}

commit anna 300 "Initial project setup" README.md "# demo"
commit anna 260 "feat(api): add health endpoint" api.txt "GET /health"
commit ben 245 "docs: explain local setup" README.md "Run ./dev.sh"
git -C "$repo" switch -q -c feature/session-cache
commit claude 235 "feat(cache): cache sessions for five minutes" cache.txt "ttl = 300"
git -C "$repo" switch -q main
commit ben 200 "fix(api): return 503 when db is down" api.txt "503 when db is down"
git -C "$repo" switch -q feature/session-cache
commit claude 190 "test(cache): cover expiry" cache_test.txt "expires after ttl"
git -C "$repo" switch -q main
GIT_AUTHOR_NAME="${anna[0]}" GIT_AUTHOR_EMAIL="${anna[1]}" GIT_AUTHOR_DATE="@$((now - 185 * 60))" \
GIT_COMMITTER_NAME="${anna[0]}" GIT_COMMITTER_EMAIL="${anna[1]}" GIT_COMMITTER_DATE="@$((now - 185 * 60))" \
  git -C "$repo" merge -q --no-ff -m "Merge branch 'feature/session-cache'" feature/session-cache
git -C "$repo" tag v0.1.0
commit anna 170 "chore: bump deps" deps.txt "lib 2.0"

git init -q --bare -b main "$dir/origin.git"
git -C "$repo" remote add origin "$dir/origin.git"
git -C "$repo" push -q -u origin main feature/session-cache

git -C "$repo" branch codex/rate-limit
git -C "$repo" switch -q -c claude/fix-login
commit claude 120 "fix(auth): keep the redirect after login" auth.txt "keep redirect"
commit claude 65 "fix(auth): handle expired tokens" auth.txt "refresh expired tokens"
git -C "$repo" push -q -u origin claude/fix-login
git -C "$repo" switch -q main
commit anna 60 "refactor(api): split handlers" api.txt "handlers split"

# Worktrees with uncommitted changes, like in the screenshot.
git -C "$repo" worktree add -q "$dir/claude" claude/fix-login
echo "wip" >> "$dir/claude/auth.txt"
git -C "$repo" worktree add -q "$dir/codex" codex/rate-limit
echo "limit = 10/s" >> "$dir/codex/api.txt"
echo "wip" >> "$dir/codex/deps.txt"

# Two modified and two new files in the main worktree.
echo "more" >> "$repo/api.txt"
echo "more" >> "$repo/README.md"
echo "new" > "$repo/limits.txt"
echo "new" > "$repo/notes.txt"

echo "$repo"
