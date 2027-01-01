#!/bin/bash
# Put the programs for one system into an archive in target/dist/: pack.sh v0.1.0 aarch64-apple-darwin target/release
set -euo pipefail
version=$1 target=$2 programs=$3
cd "$(dirname "$0")/.."

name=binc-$version-$target
suffix=
case $target in *windows*) suffix=.exe ;; esac
rm -rf "target/dist/$name"
mkdir -p "target/dist/$name"
cp "$programs/binc$suffix" "$programs/binc-server$suffix" LICENSE "target/dist/$name/"

"$programs/binc$suffix" --version
"$programs/binc-server$suffix" --version

# These call `binc` as they are made with it, so without a folder. On Windows, `binc completions powershell` makes one.
if [ -z "$suffix" ]; then
    mkdir "target/dist/$name/completions"
    for shell in bash fish zsh; do
        case $shell in zsh) file=_binc ;; *) file=binc.$shell ;; esac
        PATH="$(cd "$programs" && pwd):$PATH" binc completions $shell > "target/dist/$name/completions/$file"
    done
    # zsh loads this file when it is needed for the first time, and then it only says what to call the next time
    echo '[[ ${funcstack[1]} != _binc ]] || _clap_dynamic_completer_binc "$@"' >> "target/dist/$name/completions/_binc"
fi

cd target/dist
if [ -n "$suffix" ]; then
    7z a -bso0 "$name.zip" "$name"
else
    tar -czf "$name.tar.gz" "$name"
fi
rm -r "$name"
