#!/bin/sh
set -eu

cd "$(dirname "$0")/../.."

LIMINE_TAG=${LIMINE_TAG:-v12.11.1}
BUILD=build
ISO_ROOT=$BUILD/iso_root
mkdir -p "$ISO_ROOT/boot/limine" "$ISO_ROOT/EFI/BOOT" "$BUILD/limine"

# The sepulcher's ground: a fresh 16 MiB platter, 32768 sectors of quiet.
dd if=/dev/zero of="$BUILD/disk.img" bs=1M count=16 status=none

cargo build -p sexton --release --target x86_64-unknown-none
cp target/x86_64-unknown-none/release/sexton "$BUILD/sexton.elf"
cargo build -p phantom --release --target x86_64-unknown-none
cp target/x86_64-unknown-none/release/phantom "$BUILD/phantom.elf"
cargo build -p ossuary --release --target x86_64-unknown-none
cp target/x86_64-unknown-none/release/ossuary "$BUILD/ossuary.elf"
cargo build -p graft --release --target x86_64-unknown-none
cp target/x86_64-unknown-none/release/graft "$BUILD/graft.elf"
SEXTON_BIN="$BUILD/sexton.elf" PHANTOM_BIN="$BUILD/phantom.elf" OSSUARY_BIN="$BUILD/ossuary.elf" GRAFT_BIN="$BUILD/graft.elf" cargo build -p marrow --release --target x86_64-unknown-none
cp target/x86_64-unknown-none/release/marrow "$ISO_ROOT/boot/kernel"
cp tools/requiem/limine.conf "$ISO_ROOT/boot/limine/limine.conf"

if [ ! -x "$BUILD/limine/limine-binary/limine" ]; then
    curl -fL -o "$BUILD/limine.zip" "https://github.com/Limine-Bootloader/Limine/releases/download/$LIMINE_TAG/limine-binary.zip"
    unzip -oq "$BUILD/limine.zip" -d "$BUILD/limine"
    cc -O2 -std=c99 -D_FILE_OFFSET_BITS=64 "$BUILD/limine/limine-binary/limine.c" -o "$BUILD/limine/limine-binary/limine"
fi

cp "$BUILD/limine/limine-binary/limine-bios.sys" "$ISO_ROOT/boot/limine/"
cp "$BUILD/limine/limine-binary/limine-bios-cd.bin" "$ISO_ROOT/boot/limine/"
cp "$BUILD/limine/limine-binary/limine-uefi-cd.bin" "$ISO_ROOT/boot/limine/"
cp "$BUILD/limine/limine-binary/BOOTX64.EFI" "$ISO_ROOT/EFI/BOOT/"
cp "$BUILD/limine/limine-binary/BOOTIA32.EFI" "$ISO_ROOT/EFI/BOOT/"

xorriso -as mkisofs -R -r -J \
    -b boot/limine/limine-bios-cd.bin -no-emul-boot -boot-load-size 4 -boot-info-table \
    -hfsplus -apm-block-size 2048 \
    --efi-boot boot/limine/limine-uefi-cd.bin \
    -efi-boot-part --efi-boot-image --protective-msdos-label \
    "$ISO_ROOT" -o necrosis.iso

"$BUILD/limine/limine-binary/limine" bios-install necrosis.iso

echo "necrosis.iso is ready"
