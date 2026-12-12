#!/bin/sh
set -eu

if [ "$#" -ne 1 ]; then
    printf 'Usage: %s /path/to/llama.cpp\n' "$0" >&2
    exit 2
fi

engine_source=$(realpath "$1")
cd "$(dirname "$0")/.."
project=$(pwd -P)
engine_revision=e5cd6e34ba1070a3e39c49d2388d7f188ef4fe35
engine_path=/usr/lib/correcte/llama-server

if [ "$(dpkg --print-architecture)" != amd64 ] || [ "$(uname -m)" != x86_64 ]; then
    printf 'Build this package on Debian 13 amd64.\n' >&2
    exit 1
fi
if [ "$(git -C "$engine_source" rev-parse HEAD)" != "$engine_revision" ] ||
    [ -n "$(git -C "$engine_source" status --porcelain --untracked-files=no)" ]; then
    printf 'Use an unmodified llama.cpp checkout at %s.\n' "$engine_revision" >&2
    exit 1
fi

engine_build="$project/target/deb-build/llama-cpu"
cmake -S "$engine_source" -B "$engine_build" \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_BUILD_WITH_INSTALL_RPATH=ON \
    -DCMAKE_INSTALL_RPATH='$ORIGIN' -DBUILD_SHARED_LIBS=ON \
    -DGGML_NATIVE=OFF -DGGML_BACKEND_DL=ON -DGGML_CPU_ALL_VARIANTS=ON \
    -DLLAMA_OPENSSL=OFF -DLLAMA_BUILD_UI=OFF -DLLAMA_BUILD_APP=OFF \
    -DLLAMA_BUILD_TESTS=OFF -DLLAMA_BUILD_EXAMPLES=OFF
cmake --build "$engine_build" --target llama-server
CORRECTE_PACKAGED_LLAMA_SERVER="$engine_path" cargo build --release --locked --target-dir "$project/target"

package_id=$(cargo pkgid --locked)
package_version=${package_id##*#}
version="${package_version##*@}-1"
maintainer=${DEB_MAINTAINER:-$(git log -1 --format='%an <%ae>')}
destination="$project/target/debian"
mkdir -p "$destination"
build=$(mktemp -d "$destination/.build.XXXXXX")
trap 'rm -rf -- "$build"' EXIT
cd "$build"

package=debian/correcte
engine_dir="$package${engine_path%/*}"
doc_dir="$package/usr/share/doc/correcte"
mkdir -p "$package/DEBIAN"
install -Dm755 "$project/target/release/correcte" "$package/usr/bin/correcte"
install -Dm755 "$engine_build/bin/llama-server" "$package$engine_path"
cp -a "$engine_build"/bin/lib*.so* "$engine_dir/"
install -Dm644 "$engine_source/LICENSE" "$doc_dir/llama.cpp-LICENSE"
install -Dm644 "$engine_source/licenses/LICENSE-jsonhpp" "$doc_dir/llama.cpp-LICENSE-jsonhpp"
install -Dm644 "$engine_source/vendor/cpp-httplib/LICENSE" "$doc_dir/llama.cpp-LICENSE-httplib"
install -Dm644 "$project/ui/assets/Basteleur-LICENSE.txt" "$doc_dir/Basteleur-LICENSE.txt"
install -Dm644 "$project/ui/assets/Ysabeau-LICENSE.txt" "$doc_dir/Ysabeau-LICENSE.txt"
printf '%s\n' "$engine_revision" > "$doc_dir/llama.cpp-revision"

printf 'Source: correcte\n\nPackage: correcte\nArchitecture: amd64\n' > debian/control
: > debian/shlibs.local
set -- "$package/usr/bin/correcte" "$package$engine_path"
for library in "$engine_dir"/lib*.so*; do
    [ -L "$library" ] && continue
    chmod 644 "$library"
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
