#!/bin/bash
# Print the Homebrew formula of a release: formula.sh v0.1.0 target/dist/SHA256SUMS
set -euo pipefail
version=${1#v} sums=$2

formula=$(sed "s/@VERSION@/$version/g" "$(dirname "$0")/binc.rb")
for target in {aarch64,x86_64}-{apple-darwin,unknown-linux-gnu}; do
    sum=$(awk -v name="binc-v$version-$target.tar.gz" '$2 == name || $2 == "*" name { print $1 }' "$sums")
    [[ $sum =~ ^[0-9a-f]{64}$ ]] || { echo "no checksum for $target in $sums" >&2; exit 1; }
    formula=${formula//@$target@/$sum}
done
# The first line is about the template
echo "$formula" | tail -n +2
