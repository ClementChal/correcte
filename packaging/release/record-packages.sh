#!/bin/bash
set -euo pipefail
if [[ $# != 4 ]]; then
    echo "Usage: $0 PACKAGE_DIRECTORY SOURCE_SHA ENGINE_REVISION QUALIFIED" >&2
    exit 2
fi
cd "$(realpath "$1")"
source_sha=$2 engine_revision=$3 qualified=$4
[[ "$source_sha" =~ ^[0-9a-f]{40}$ && "$engine_revision" =~ ^[0-9a-f]{40}$ ]]
[[ "$qualified" == true || "$qualified" == false ]]
archive=(*.deb)
installer=(*.exe)
[[ ${#archive[@]} == 1 && ${#installer[@]} == 1 ]]
version=$(dpkg-deb --field "${archive[0]}" Version)
version=${version%-1}
[[ "${archive[0]}" == "correcte_${version}-1_amd64.deb" ]]
[[ "${installer[0]}" == "Correcte-Setup-${version}-x86_64.exe" ]]
printf 'version=%s\ncommit=%s\nengine_revision=%s\nqualified=%s\n' \
    "$version" "$source_sha" "$engine_revision" "$qualified" > build-info.txt
sha256sum -- "${archive[0]}" "${installer[0]}" > SHA256SUMS
