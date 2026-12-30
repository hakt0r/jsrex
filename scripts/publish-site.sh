#!/usr/bin/env sh
# Publish site/ as a standalone static tree on the gh-pages branch. The commit
# is built in a temporary repository, so the working tree, index and main
# branch are never touched.
#
# Usage: scripts/publish-site.sh [--source DIR] [--remote NAME] [--branch NAME]
#                               [--url URL] [--dry-run]
set -eu

usage() {
  printf '%s\n' "usage: $0 [--source DIR] [--remote NAME] [--branch NAME] [--url URL] [--dry-run]" >&2
  exit 2
}

die() {
  printf 'publish-site: %s\n' "$1" >&2
  exit 1
}

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
source_dir=$root/site
remote=github
branch=gh-pages
push_url=
dry_run=0

while [ $# -gt 0 ]; do
  case $1 in
    --source)
      [ $# -ge 2 ] || usage
      source_dir=$2
      shift 2
      ;;
    --remote)
      [ $# -ge 2 ] || usage
      remote=$2
      shift 2
      ;;
    --branch)
      [ $# -ge 2 ] || usage
      branch=$2
      shift 2
      ;;
    --url)
      [ $# -ge 2 ] || usage
      push_url=$2
      shift 2
      ;;
    --dry-run)
      dry_run=1
      shift
      ;;
    -h|--help)
      usage
      ;;
    *)
      printf 'publish-site: unknown argument: %s\n' "$1" >&2
      usage
      ;;
  esac
done

case $source_dir in
  /*) ;;
  *) source_dir=$root/$source_dir ;;
esac

[ -d "$source_dir" ] || die "missing source directory: $source_dir"
for required in index.html styles.css site.js assets/logo.svg assets/logo.png; do
  [ -f "$source_dir/$required" ] || die "missing $source_dir/$required"
done

if [ -z "$push_url" ] && [ -n "${JSREX_SITE_URL:-}" ]; then
  push_url=$JSREX_SITE_URL
fi

if [ -z "$push_url" ]; then
  push_url=$(git -C "$root" remote get-url "$remote" 2>/dev/null) || die "no git remote named $remote (use --url)"
fi

display_url() {
  printf '%s' "$push_url" | sed 's#//[^@/]*@#//***@#'
}

tmp=$(mktemp -d "${TMPDIR:-/tmp}/jsrex-site.XXXXXX")
trap 'rm -rf "$tmp"' EXIT HUP INT TERM

cp -R "$source_dir/." "$tmp/"
rm -f "$tmp/README.md"
: > "$tmp/.nojekyll"

if grep -rIq 'hazel\.example' "$tmp"; then
  die 'staged site references a private host'
fi

git -C "$tmp" init -q
git -C "$tmp" symbolic-ref HEAD "refs/heads/$branch"
git -C "$tmp" add -A

[ -n "$(git -C "$tmp" diff --cached --name-only)" ] || die 'nothing to publish'

if ! git -C "$tmp" config user.name >/dev/null 2>&1; then
  git -C "$tmp" config user.name jsrex
  git -C "$tmp" config user.email jsrex@localhost
fi

rev=$(git -C "$root" rev-parse --short HEAD 2>/dev/null || true)
[ -n "$rev" ] || rev=site
git -C "$tmp" commit -q -m "site: publish $rev"

count=$(git -C "$tmp" ls-files | wc -l | tr -d ' ')
commit=$(git -C "$tmp" rev-parse --short HEAD)
url=$(display_url)

if [ "$dry_run" -eq 1 ]; then
  printf 'dry-run: staged %s files as %s\n' "$count" "$commit"
  git -C "$tmp" ls-files | sed 's/^/  /'
  printf 'dry-run: would force-push to %s (%s)\n' "$url" "$branch"
  exit 0
fi

git -C "$tmp" push --force "$push_url" "HEAD:refs/heads/$branch"
printf 'published %s files (%s) to %s as %s\n' "$count" "$commit" "$url" "$branch"
