#!/bin/sh
# Installs the latest codeto3d release for macOS or Linux:
#   curl -fsSL https://raw.githubusercontent.com/mooumari/codeto3d/master/install.sh | sh
# Puts the `codeto3d` command in $CODETO3D_DIR (default: ~/.local/bin);
# $CODETO3D_VERSION picks a release (default: the newest).
set -eu

repo="mooumari/codeto3d"
dir="${CODETO3D_DIR:-$HOME/.local/bin}"

case "$(uname -s)" in
  Darwin) os="apple-darwin" ;;
  Linux) os="unknown-linux-gnu" ;;
  *) echo "codeto3d: no ready build for $(uname -s); on Windows, in PowerShell: irm https://raw.githubusercontent.com/$repo/master/install.ps1 | iex" >&2; exit 1 ;;
esac
case "$(uname -m)" in
  arm64 | aarch64) arch="aarch64" ;;
  x86_64 | amd64) arch="x86_64" ;;
  *) echo "codeto3d: no ready build for $(uname -m)" >&2; exit 1 ;;
esac
target="$arch-$os"

# The newest release, pre-releases included (0.x releases are marked as previews),
# from the releases feed (the GitHub API limits requests without a login), or the
# one in $CODETO3D_VERSION (for example v0.1.2).
tag="${CODETO3D_VERSION:-}"
if [ -z "$tag" ]; then
  tag=$(curl -fsSL "https://github.com/$repo/releases.atom" |
    grep -o 'releases/tag/[^"<]*' | head -n 1 | sed 's#releases/tag/##')
fi
[ -n "$tag" ] || { echo "codeto3d: could not find a release" >&2; exit 1; }

name="codeto3d-$tag-$target"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
echo "downloading $name"
curl -fsSL "https://github.com/$repo/releases/download/$tag/$name.tar.gz" -o "$tmp/$name.tar.gz"
tar xzf "$tmp/$name.tar.gz" -C "$tmp"
mkdir -p "$dir"
mv "$tmp/$name/codeto3d" "$dir/codeto3d"
chmod +x "$dir/codeto3d"
echo "installed $dir/codeto3d ($tag)"

case ":$PATH:" in
  *":$dir:"*) ;;
  *) echo "add it to your PATH: export PATH=\"$dir:\$PATH\"" ;;
esac
