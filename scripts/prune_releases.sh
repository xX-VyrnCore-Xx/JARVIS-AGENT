#!/usr/bin/env bash
# Prune old releases and orphan version tags. DRY RUN unless APPLY=1 (deleting a release and its tag cannot be undone).
# Keeps the newest KEEP published releases (default 5) and never touches the one marked Latest.
# Removes: older published releases (with their tag), stale drafts (older than 1 day), and `vX.Y.Z` tags that have no release.
# Needs: gh, authenticated, `contents: write` to apply. Reads only otherwise.
set -euo pipefail
repo="${GITHUB_REPOSITORY:-$(git remote get-url origin | sed -E 's#^.*github.com[:/]##; s#(\.git)?$##')}"
keep="${KEEP:-5}"
apply="${APPLY:-0}"
[[ "$keep" =~ ^[0-9]+$ && "$keep" -ge 1 ]] || { echo "KEEP must be an integer >= 1" >&2; exit 2; }

act() { # act <description> <command...>
  local d="$1"; shift
  if [ "$apply" = 1 ]; then echo "DELETE  $d"; "$@"; else echo "would delete  $d"; fi
}

mapfile -t rel < <(gh api --paginate "repos/$repo/releases?per_page=100" \
  --jq '.[] | [.id, .tag_name, .draft, .created_at, (.tag_name == "")] | @tsv')
mapfile -t latest < <(gh api "repos/$repo/releases/latest" --jq .tag_name 2>/dev/null || true)
now=$(date -u +%s)
n=0
declare -A has_release
while IFS=$'\t' read -r id tag draft created _; do
  [ -n "$id" ] || continue
  has_release["$tag"]=1
  age=$(( now - $(date -u -d "$created" +%s) ))
  if [ "$draft" = true ]; then
    if [ "$age" -gt 86400 ]; then act "draft release $id ($tag)" gh api -X DELETE "repos/$repo/releases/$id"; fi
    continue
  fi
  n=$((n + 1))
  if [ "$n" -le "$keep" ] || [ "$tag" = "${latest[0]:-}" ]; then echo "keep    $tag"; continue; fi
  act "release $tag" gh release delete "$tag" --repo "$repo" --cleanup-tag --yes
done < <(printf '%s\n' "${rel[@]}" | sort -t$'\t' -k4,4r)

# Orphan tags: version-shaped tags without a release (left behind by failed publishes).
while read -r tag; do
  [ -n "$tag" ] || continue
  [ -z "${has_release[$tag]:-}" ] || continue
  act "orphan tag $tag" gh api -X DELETE "repos/$repo/git/refs/tags/$tag"
done < <(gh api --paginate "repos/$repo/tags?per_page=100" --jq '.[].name' | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' || true)
[ "$apply" = 1 ] || echo "(dry run: set APPLY=1 to delete)"
