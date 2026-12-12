#!/bin/sh
set -eu

engine_source=$(realpath "${1:?Usage: stage.sh /path/to/llama.cpp}")
cd "$(dirname "$0")/../.."
project=$(pwd -P)
engine_revision=$(cat packaging/engine-revision.txt)
test "$(git -C "$engine_source" rev-parse HEAD)" = "$engine_revision"
test -z "$(git -C "$engine_source" status --porcelain --untracked-files=no)"
engine_build="$project/target/dist/linux-x86_64/llama-cpu"
engine_path=/usr/lib/correcte/llama-server
destination="$project/target/dist/linux-x86_64"
mkdir -p "$destination"
package=$(mktemp -d "$destination/.stage.XXXXXX")
trap 'rm -rf -- "$package"' EXIT
engine_dir="$package${engine_path%/*}"
doc_dir="$package/usr/share/doc/correcte"
install -Dm755 "$project/target/release/correcte" "$package/usr/bin/correcte"
install -Dm755 "$engine_build/bin/llama-server" "$package$engine_path"
cp -a "$engine_build"/bin/lib*.so* "$engine_dir/"
install -Dm644 "$engine_source/LICENSE" "$doc_dir/llama.cpp-LICENSE"
install -Dm644 "$engine_source/licenses/LICENSE-jsonhpp" "$doc_dir/llama.cpp-LICENSE-jsonhpp"
install -Dm644 "$engine_source/vendor/cpp-httplib/LICENSE" "$doc_dir/llama.cpp-LICENSE-httplib"
install -Dm644 "$project/ui/assets/Basteleur-LICENSE.txt" "$doc_dir/Basteleur-LICENSE.txt"
install -Dm644 "$project/ui/assets/Ysabeau-LICENSE.txt" "$doc_dir/Ysabeau-LICENSE.txt"
printf '%s\n' "$engine_revision" > "$doc_dir/llama.cpp-revision"

for library in "$engine_dir"/lib*.so*; do
    [ -L "$library" ] || chmod 644 "$library"
done
package_id=$(cargo pkgid --locked)
package_version=${package_id##*#}
version=${package_version##*@}
test "$("$package/usr/bin/correcte" --version)" = "correcte $version"
printf '%s\n' "$version" > "$doc_dir/version"
engine_version=$("$package$engine_path" --version 2>&1)
printf '%s\n' "$engine_version"
printf '%s\n' "$engine_version" | grep -F "commit $(printf '%.7s' "$engine_revision")" >/dev/null
rm -rf -- "$destination/stage"
mv -- "$package" "$destination/stage"
