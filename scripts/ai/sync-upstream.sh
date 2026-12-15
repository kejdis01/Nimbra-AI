#!/usr/bin/env bash
# Takes in the latest Nimbra (github.com/nimbra-mail/desktop) on a Nimbra-AI branch.
#
#   scripts/ai/sync-upstream.sh [branch]      default: the branch checked out
#
# 1. Adds the `upstream` remote if it is missing, and fetches it.
# 2. Fast-forwards local `main` to upstream's `main` (main mirrors upstream, never changed
#    here; the script stops if it has commits of its own).
# 3. Merges `main` into the branch. On a conflict it stops, lists the conflicting files, and
#    flags any that are not a known seam (AGENTS.md: upstream files change only at seams
#    marked `nimbra-ai:`).
# 4. Re-applies GPUI's patch, builds and runs every test.
#
# Nothing is pushed. Run it on a clean working tree.

set -euo pipefail

UPSTREAM_URL=https://github.com/nimbra-mail/desktop.git

# The upstream files the AI layer changes, each at a `nimbra-ai:` mark
# (docs/ai-composer-step1-windows-cli.md, "Seams"). A conflict elsewhere means upstream
# changed something the AI layer should not have touched.
SEAMS=(
  Cargo.toml
  Cargo.lock
  src/main.rs
  src/app.rs
  src/mcp/mod.rs
  src/composer.rs
  src/editor.rs
  src/editor.html
  src/settings_window.rs
  src/webview/windows.rs
)

cd "$(git rev-parse --show-toplevel)"

branch=${1:-$(git branch --show-current)}
if [[ -z $branch || $branch == main ]]; then
  echo "sync-upstream: name the Nimbra-AI branch to update (not main)" >&2
  exit 2
fi
if [[ -n $(git status --porcelain) ]]; then
  echo "sync-upstream: the working tree has changes; commit or stash them first" >&2
  exit 2
fi

if ! git remote get-url upstream >/dev/null 2>&1; then
  git remote add upstream "$UPSTREAM_URL"
  echo "sync-upstream: added the upstream remote ($UPSTREAM_URL)"
fi
git fetch upstream --tags

# main mirrors upstream: only ever fast-forwarded.
git fetch . "upstream/main:main" 2>/dev/null || {
  echo "sync-upstream: local main has commits upstream does not; main must mirror upstream" >&2
  exit 1
}
echo "sync-upstream: main is at upstream $(git rev-parse --short main)"

git checkout "$branch"
if ! git merge --no-edit main; then
  echo
  echo "sync-upstream: the merge stopped on conflicts:"
  unexpected=0
  while IFS= read -r file; do
    seam=no
    for known in "${SEAMS[@]}"; do [[ $file == "$known" ]] && seam=yes; done
    if [[ $file == src/ai/* || $file == docs/ai-* || $file == scripts/ai/* || $file == locales/*/ai.ftl ]]; then
      seam=ours
    fi
    case $seam in
      yes) echo "  $file  (a seam: keep upstream's change and the nimbra-ai: lines)" ;;
      ours) echo "  $file  (an AI layer file)" ;;
      *) echo "  $file  (NOT a known seam)"; unexpected=1 ;;
    esac
  done < <(git diff --name-only --diff-filter=U)
  [[ $unexpected == 1 ]] && echo "Files outside the seams changed on our side: see AGENTS.md before resolving."
  echo "Resolve them, commit, then run this script again to build and test."
  exit 1
fi

# The patched GPUI may have changed with upstream.
scripts/gpui-patch.sh sync

features=()
[[ ${OS:-} == Windows_NT ]] && features=(--features vendored-openssl)
cargo build "${features[@]}"
cargo test "${features[@]}"

echo
echo "sync-upstream: $branch now has upstream $(git rev-parse --short main), builds and passes its tests."
echo "Review it (git log main@{1}..main), then push when ready."
