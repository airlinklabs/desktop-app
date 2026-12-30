#!/usr/bin/env sh
# Builds the Fabric mod and puts the jar where the desktop app embeds it (`core/resources/airlink-mod.jar`).
set -eu
root="$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"
cd "$root/minecraft-mod"
./gradlew build --console=plain
mkdir -p "$root/core/resources"
cp build/libs/airlink-mod-1.0.0.jar "$root/core/resources/airlink-mod.jar"
echo "core/resources/airlink-mod.jar is up to date"
