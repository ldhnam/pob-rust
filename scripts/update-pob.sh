#!/usr/bin/env bash
# Moves the Path of Building checkout to a release tag:
#   1. finds the tag's commit on GitHub,
#   2. writes the tag and commit into upstream.toml,
#   3. runs `cargo xtask fetch-upstream` to check that commit out in upstream/PathOfBuilding/.
#
# Usage:
#   scripts/update-pob.sh [TAG] [--regen] [--dry-run]
#
#   TAG        a release tag such as v2.69.0 (default: the newest vX.Y.Z tag)
#   --regen    afterwards also regenerate data, generated code and tree assets (pob-export)
#   --dry-run  only print what would change
#
# After updating, run the commit gate (CLAUDE.md). Failing fixture tests point at PoB logic that
# changed and needs porting; `git -C upstream/PathOfBuilding diff OLD NEW --stat -- src/Modules
# src/Classes src/Data` lists the changed Lua files.
set -euo pipefail

cd "$(dirname "$0")/.."
config=upstream.toml
repo=$(sed -n 's/^repo = "\(.*\)"/\1/p' "$config")

tag=""
regen=false
dry_run=false
for arg in "$@"; do
  case "$arg" in
    --regen) regen=true ;;
    --dry-run) dry_run=true ;;
    -h|--help) sed -n '2,17p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) echo "unknown option: $arg" >&2; exit 1 ;;
    *) tag=$arg ;;
  esac
done

# 1. The tag (newest release by default) and its commit. An annotated tag lists the tag object
#    and, with `^{}`, the commit it points to; the commit is what we pin.
if [[ -z "$tag" ]]; then
  tag=$(git ls-remote --tags --refs "$repo" 'v*' \
    | sed 's|.*refs/tags/||' \
    | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' \
    | sort -V | tail -1)
fi
refs=$(git ls-remote "$repo" "refs/tags/$tag" "refs/tags/$tag^{}")
if [[ -z "$refs" ]]; then
  echo "tag $tag not found in $repo" >&2
  exit 1
fi
commit=$(echo "$refs" | grep '\^{}$' | cut -f1 || true)
[[ -n "$commit" ]] || commit=$(echo "$refs" | head -1 | cut -f1)

old_tag=$(sed -n 's/^tag = "\(.*\)"/\1/p' "$config")
old_commit=$(sed -n 's/^commit = "\(.*\)"/\1/p' "$config")
echo "pinned: $old_tag ($old_commit)"
echo "target: $tag ($commit)"
if $dry_run; then
  exit 0
fi

# 2. The new pin.
if [[ "$commit" != "$old_commit" ]]; then
  sed -i.bak -e "s/^tag = \".*\"/tag = \"$tag\"/" -e "s/^commit = \".*\"/commit = \"$commit\"/" "$config"
  rm -f "$config.bak"
  echo "updated $config"
fi

# 3. The checkout.
cargo xtask fetch-upstream

if $regen; then
  cargo run --release -p pob-export -- export
  cargo run --release -p pob-export -- codegen
  cargo run --release -p pob-export -- assets
fi
