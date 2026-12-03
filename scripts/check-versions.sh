#!/usr/bin/env bash
# The crate and the Vue package are released together, at one version:
# Cargo.toml's. Fails when vue/package.json says otherwise, or, given a
# version (a release's, without its `v`), when that is not the version, or
# the changelog has no dated entry for it.
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(sed -n '/^\[package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
[ -n "$version" ] || { echo "no version in Cargo.toml's [package]" >&2; exit 1; }

wrong=0
package=$(node -p 'require("./vue/package.json").version')
[ "$package" = "$version" ] || { echo "vue/package.json says $package, and Cargo.toml $version" >&2; wrong=1; }

if [ $# -gt 0 ]; then
  [ "$1" = "$version" ] || { echo "the release is $1, and Cargo.toml says $version" >&2; wrong=1; }
  grep -q "^## $version — [0-9]\{4\}-[0-9]\{2\}-[0-9]\{2\}$" CHANGELOG.md \
    || { echo "CHANGELOG.md has no entry \"## $version — <date>\"" >&2; wrong=1; }
fi

[ "$wrong" = 0 ] && echo "every version is $version"
exit "$wrong"
