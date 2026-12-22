#!/usr/bin/env bash
# Cuts a release: bumps the version, waits for main's CI on that commit to go green, then tags
# and pushes vX.Y.Z, which runs .github/workflows/release.yml. Run through `just release`.
#
#   scripts/release.sh patch|minor|major   bump from the version in Cargo.toml
#   scripts/release.sh 1.2.3               exactly this version; the one already in Cargo.toml
#                                          is fine too (first release, or a retry after red CI)
#
# DRY_RUN=1 checks everything and prints the tag, but changes and pushes nothing.
set -euo pipefail

die() { echo "release: $*" >&2; exit 1; }

[[ $# -eq 1 ]] || die "usage: just release patch|minor|major|X.Y.Z"
cd "$(git rev-parse --show-toplevel)"
command -v gh >/dev/null || die "needs the GitHub CLI (gh), logged in"

current="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)"
[[ "$current" =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)$ ]] || die "can't parse version '$current' in Cargo.toml"
major="${BASH_REMATCH[1]}" minor="${BASH_REMATCH[2]}" patch="${BASH_REMATCH[3]}"
case "$1" in
  patch) next="$major.$minor.$((patch + 1))" ;;
  minor) next="$major.$((minor + 1)).0" ;;
  major) next="$((major + 1)).0.0" ;;
  *) next="$1" ;;
esac
[[ "$next" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "'$next' is not patch, minor, major or X.Y.Z"
tag="v$next"

[[ "$(git branch --show-current)" == main ]] || die "not on main"
[[ -z "$(git status --porcelain)" ]] || die "the working tree is not clean"
git fetch -q origin main --tags
[[ "$(git rev-parse HEAD)" == "$(git rev-parse origin/main)" ]] || die "HEAD is not origin/main (push or pull first)"
existing="$(git tag --points-at HEAD -l 'v*')"
[[ -z "$existing" ]] || die "HEAD is already tagged: $existing"
! git rev-parse -q --verify "refs/tags/$tag" >/dev/null || die "$tag already exists"
# Without it the release would go out, but the formula wouldn't.
gh secret list --json name -q '.[].name' | grep -qx HOMEBREW_TAP_TOKEN \
  || die "the repository secret HOMEBREW_TAP_TOKEN is missing (see CLAUDE.md, Releases)"

echo "release: $tag (Cargo.toml says $current) on top of $(git log -1 --format='%h %s')"
if [[ -n "${DRY_RUN:-}" ]]; then echo "release: dry run, stopping here"; exit 0; fi

if [[ "$next" != "$current" ]]; then
  # The tree was clean, so this only undoes the bump.
  trap 'git checkout -q HEAD -- Cargo.toml Cargo.lock; echo "release: version bump reverted" >&2' ERR
  sed -i.bak "s/^version = \"$current\"$/version = \"$next\"/" Cargo.toml
  rm Cargo.toml.bak
  cargo update --workspace --quiet # only the workspace's own entries in Cargo.lock
  git commit -q -m "Release $tag" Cargo.toml Cargo.lock
  trap - ERR
  git push -q origin main
  echo "release: pushed the version bump"
fi
sha="$(git rev-parse HEAD)"

# Find a workflow's run for this commit. Right after a push the run takes a few seconds to
# appear, so retry for about a minute.
find_run() {
  local workflow="$1" event="$2" id
  for _ in $(seq 30); do
    id="$(gh run list -w "$workflow" -e "$event" -c "$sha" -L1 --json databaseId -q '.[0].databaseId')"
    if [[ -n "$id" ]]; then echo "$id"; return; fi
    sleep 2
  done
  return 1
}

ci="$(find_run ci.yml push)" || die "no ci run on main for ${sha:0:7}"
echo "release: waiting for ci (run $ci)"
gh run watch "$ci" --exit-status \
  || die "ci is not green for ${sha:0:7}: $(gh run view "$ci" --json url -q .url). Fix it, then: just release $next"
echo "release: ci is green"

git tag -a "$tag" -m "$tag"
git push -q origin "$tag"
echo "release: pushed $tag"

# Following the release run is a convenience: Ctrl-C stops watching, not the release.
run="$(find_run release.yml push)" || die "pushed $tag, but found no release run to follow"
echo "release: following the release workflow (run $run)"
gh run watch "$run" --exit-status \
  || die "the release workflow failed: $(gh run view "$run" --json url -q .url)"
echo "release: $tag is out ($(gh release view "$tag" --json url -q .url))"
