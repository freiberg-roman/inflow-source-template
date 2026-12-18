#!/usr/bin/env bash
#
# Starts a new source from template/: a folder of its own, ready to become a repository.
#
#   ./new-source.sh <name> [<folder>] [<port>]
#
#   name     what the hub calls the source: lowercase letters, digits and hyphens, at most 32 characters
#   folder   where to put it (default: ../inflow-source-<name>)
#   port     the port it listens on (default: 7200)

set -euo pipefail

name="${1:-}"
if [[ ! "$name" =~ ^[a-z0-9]([a-z0-9-]{0,30}[a-z0-9])?$ ]]; then
  echo "usage: $0 <name> [<folder>] [<port>]" >&2
  echo "a source's name is lowercase letters, digits and hyphens, at most 32 characters, e.g. hackernews" >&2
  exit 2
fi
here="$(cd "$(dirname "$0")" && pwd)"
folder="${2:-$here/../inflow-source-$name}"
port="${3:-7200}"
if [[ ! "$port" =~ ^[0-9]{2,5}$ ]]; then
  echo "the port is a number, e.g. 7200" >&2
  exit 2
fi
if [[ -e "$folder" ]]; then
  echo "$folder exists already" >&2
  exit 1
fi

mkdir -p "$folder"
folder="$(cd "$folder" && pwd)"
cp -R "$here/template/." "$folder/"
# The template is the source "example" on port 7200.
grep -rlZ -e example -e 7200 "$folder" --exclude=Cargo.lock --exclude=bridge.json | while IFS= read -r -d '' file; do
  sed -i.bak \
    -e "s/inflow-source-example/inflow-source-$name/g" \
    -e "s/source: \"example\"/source: \"$name\"/" \
    -e "s/\"example:/\"$name:/" \
    -e "s/example=http/$name=http/" \
    -e "s/7200/$port/g" \
    "$file"
  rm -f "$file.bak"
done
sed -i.bak -e "s/\"name\": \"example\"/\"name\": \"$name\"/" -e "s/7200/$port/" "$folder/bridge.json" && rm -f "$folder/bridge.json.bak"
sed -i.bak -e "s/^name = \"inflow-source-example\"/name = \"inflow-source-$name\"/" "$folder/Cargo.lock" && rm -f "$folder/Cargo.lock.bak"

git -C "$folder" init -q -b main 2>/dev/null || git -C "$folder" init -q
echo "$folder is the source \"$name\", listening on port $port."
echo "Next: write src/main.rs, then  cargo test && cargo run  and check it with inflow-check."
