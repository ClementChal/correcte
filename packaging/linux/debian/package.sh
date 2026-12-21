#!/bin/sh
set -eu

stage=$(realpath "${1:?Usage: package.sh STAGE OUTPUT_DIRECTORY}")
destination=$(realpath -m "${2:?Missing output directory}")
project=$(CDPATH= cd -- "$(dirname "$0")/../../.." && pwd -P)
if [ "$(dpkg --print-architecture)" != amd64 ] ||
    ! ( . /etc/os-release && test "$ID:$VERSION_ID" = debian:13 ); then
    printf 'Package this distribution on Debian 13 amd64.\n' >&2
    exit 1
fi
engine_path=/usr/lib/correcte/llama-server
test -x "$stage/usr/bin/correcte"
test -x "$stage$engine_path"
test "$(cat "$stage/usr/share/doc/correcte/llama.cpp-revision")" = "$(cat "$project/packaging/engine-revision.txt")"
version=$(cat "$stage/usr/share/doc/correcte/version")-1
dpkg --validate-version "$version"
# Checkout's temporary Git configuration may not survive between container steps.
# Trust only this script's repository, only for this metadata lookup.
maintainer=${DEB_MAINTAINER:-$(git -c safe.directory="$project" -C "$project" log -1 --format='%an <%ae>')}
mkdir -p "$destination"
build=$(mktemp -d "$destination/.build.XXXXXX")
trap 'rm -rf -- "$build"' EXIT
cd "$build"

package=debian/correcte
engine_dir="$package${engine_path%/*}"
mkdir -p "$package"
cp -a "$stage/." "$package/"
mkdir "$package/DEBIAN"
printf 'Source: correcte\n\nPackage: correcte\nArchitecture: amd64\n' > debian/control
: > debian/shlibs.local
set -- "$package/usr/bin/correcte" "$package$engine_path"
for library in "$engine_dir"/lib*.so* "$engine_dir"/backends/lib*.so*; do
    [ -L "$library" ] && continue
    set -- "$@" "$library"
    soname=$(readelf -d "$library" | sed -n 's/.*(SONAME).*\[\([^]]*\)\].*/\1/p')
    case "$soname" in
        *.so.[0-9]*)
            printf '%s %s correcte\n' "${soname%.so.*}" "${soname##*.so.}" >> debian/shlibs.local
            ;;
    esac
done
dependencies=$(dpkg-shlibdeps -O -xcorrecte -l"$engine_dir" "$@")
strip --strip-unneeded "$@"
"$package$engine_path" --version

cat > "$package/DEBIAN/control" <<EOF
Package: correcte
Version: $version
Architecture: amd64
Maintainer: $maintainer
Section: text
Priority: optional
Depends: ${dependencies#shlibs:Depends=}, ca-certificates, curl, libx11-6, libx11-xcb1, libxcursor1, libxkbcommon-x11-0
Description: Correct clipboard text locally
 Correcte opens a keyboard-driven editor and corrects text with a local GGUF model.
EOF

archive="correcte_${version}_amd64.deb"
dpkg-deb --root-owner-group --build "$package" "$archive"
mv -- "$archive" "$destination/$archive"
printf 'Package: %s\n' "$destination/$archive"
