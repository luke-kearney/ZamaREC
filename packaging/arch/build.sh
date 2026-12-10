#!/usr/bin/env bash
# Builds the Arch package (Arch, CachyOS, EndeavourOS, Manjaro): dist/arch/zamarec-x86_64.pkg.tar.zst
#
#   /usr/lib/zamarec/daemon   the daemon (runs on the system's aspnet-runtime, a dependency of the package)
#   /usr/lib/zamarec/tray     the tray icon
#   /usr/bin/zamarec          the command line (NativeAOT)
#   plus the two systemd user units, the menu entry and the icons
#
# Needs dotnet-sdk, aspnet-targeting-pack, clang and base-devel (makepkg); makepkg refuses to run as root.
# Installing the result: sudo pacman -U dist/arch/zamarec-x86_64.pkg.tar.zst
# install.sh (build and install under ~/.local) is separate and unchanged by this.
set -euo pipefail
cd "$(dirname "$0")/../.."

OUT=$PWD/${1:-dist/arch}
# CI sets the release version; a local build keeps Directory.Build.props' MAJOR.MINOR.0-dev.
VERSION=${ZAMAREC_VERSION:-$(grep -oP '(?<=<ZamaRecVersion>)[^<]+' Directory.Build.props).0-dev}

rm -rf "$OUT"
mkdir -p "$OUT/stage"

echo ">> publishing daemon"
dotnet publish src/ZamaRec.Daemon -c Release -o "$OUT/stage/daemon" --nologo -v q -p:Version="$VERSION"
echo ">> publishing tray"
dotnet publish src/ZamaRec.Tray -c Release -o "$OUT/stage/tray" --nologo -v q -p:Version="$VERSION"
echo ">> publishing cli (NativeAOT)"
dotnet publish src/ZamaRec.Cli -c Release -r linux-x64 -o "$OUT/stage/cli" --nologo -v q -p:Version="$VERSION"
rm -f "$OUT"/stage/*/*.pdb "$OUT"/stage/cli/*.dbg

echo ">> packaging"
(cd packaging/arch && ZAMAREC_VERSION=$VERSION ZAMAREC_STAGE=$OUT/stage \
  BUILDDIR=$OUT/build PKGDEST=$OUT/pkg PKGEXT=.pkg.tar.zst makepkg --force --nodeps)
# One name for every version, so the release's latest/download link stays the same.
cp "$OUT"/pkg/zamarec-*.pkg.tar.zst "$OUT/zamarec-x86_64.pkg.tar.zst"
ls -la "$OUT/zamarec-x86_64.pkg.tar.zst"
echo "done: $OUT/zamarec-x86_64.pkg.tar.zst"
