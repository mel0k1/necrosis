#!/bin/sh
set -eu

cd "$(dirname "$0")/../.."

[ -f necrosis.iso ] || tools/requiem/forge.sh

exec qemu-system-x86_64 -M q35 -m 2G -cdrom necrosis.iso -serial stdio
