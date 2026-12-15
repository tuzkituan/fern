#!/bin/sh
# Publish a release from this machine: ./release.sh 0.2.0
# Bumps the version, tags it, builds, pushes and uploads the GitHub release
# that Fern's updater installs from.
set -eu
cd "$(dirname "$0")"
command -v nfpm >/dev/null || { echo "Install nfpm (https://nfpm.goreleaser.com) to make the packages"; exit 1; }
version="${1:?usage: ./release.sh <version>, e.g. 0.2.0}"
tag="v$version"
arch=$(uname -m)

[ "$(git branch --show-current)" = main ] || { echo "Release from main"; exit 1; }
[ -z "$(git status --porcelain)" ] || { echo "Commit or stash your changes first"; exit 1; }
git fetch -q origin
git merge-base --is-ancestor origin/main HEAD || { echo "main is behind origin/main: pull first"; exit 1; }
! git rev-parse -q --verify "refs/tags/$tag" >/dev/null || { echo "$tag already exists"; exit 1; }
prev=$(git describe --tags --abbrev=0 2>/dev/null || true)

sed -i "0,/^version = .*/s//version = \"$version\"/" Cargo.toml
cargo build --release
git commit -q -m "Release $version" Cargo.toml Cargo.lock
git tag -a "$tag" -m "Fern $version"

# A folder to unpack and ./install.sh, and the bare binary the updater fetches.
dist=target/dist
name="fern-$version-$arch-linux"
rm -rf "$dist"
mkdir -p "$dist/$name/data/icons"
cp target/release/fern install.sh README.md LICENSE "$dist/$name/"
cp data/io.github.tuzkituan.Fern.desktop "$dist/$name/data/"
cp data/icons/io.github.tuzkituan.Fern.svg "$dist/$name/data/icons/"
tar -C "$dist" -czf "$dist/$name.tar.gz" "$name"
cp target/release/fern "$dist/fern-$arch-linux"
# Packages for Debian and Ubuntu, Fedora and openSUSE, and Arch.
pkgarch=$(case "$arch" in x86_64) echo amd64;; aarch64) echo arm64;; *) echo "$arch";; esac)
for packager in deb rpm archlinux; do
    VERSION="$version" ARCH="$pkgarch" nfpm package -f packaging/nfpm.yaml -p "$packager" -t "$dist/"
done

if [ -n "$prev" ]; then
    notes=$(git log --no-merges --format='- %s' "$prev..HEAD~1")
else
    notes="First release."
fi
git push -q origin main "$tag"
gh release create "$tag" "$dist/$name.tar.gz" "$dist/fern-$arch-linux" "$dist"/*.deb "$dist"/*.rpm "$dist"/*.pkg.tar.zst --title "Fern $version" --notes "$notes"
