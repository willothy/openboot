# openboot developer tasks. Run `nix develop` first, or provide qemu, OVMF
# (OVMF_CODE/OVMF_VARS) and sgdisk, mkfs.vfat and mcopy yourself.

set positional-arguments

default:
    @just --list --unsorted

# Run host tests for the renderer and UI
test:
    cargo test --workspace --exclude openboot

# Lint everything, including the UEFI binary
clippy:
    cargo clippy --workspace --exclude openboot
    cargo clippy -p openboot --target x86_64-unknown-uefi

# Check formatting
fmt:
    cargo fmt --all --check

# Build openboot.efi (debug)
build arch="x86_64":
    cargo xtask build --arch {{arch}}

# Build openboot.efi (release)
release arch="x86_64":
    cargo xtask build --release --arch {{arch}}

# Render UI frames to target/preview as PNGs
preview res="1920x1080":
    cargo run --release -p openboot-preview -- {{res}} target/preview

# Boot openboot from a GPT disk image in a QEMU window. Extra args go to xtask.
vm *args:
    cargo xtask run --disk "$@"

# Like `vm`, with fake vendor loaders to pick from
vm-demo *args:
    cargo xtask run --disk --demo "$@"

# Boot a real kernel through openboot, e.g. `just vm-kernel /boot/vmlinuz-linux /boot/initramfs-linux.img`
vm-kernel kernel initrd="" *args:
    cargo xtask run --disk --demo --kernel {{kernel}} {{ if initrd != "" { "--initrd " + initrd } else { "" } }} {{args}}

# `vm` with NVRAM reset (forgets the last booted entry)
vm-fresh *args:
    cargo xtask run --disk --fresh "$@"

# Secure Boot VM: test keys enrolled, openboot and demo loaders signed, plus one unsigned loader
vm-sb *args:
    cargo xtask run --disk --demo --secure-boot "$@"

# Secure Boot through shim: openboot and demo loaders signed only with an enrolled MOK key
vm-shim *args:
    cargo xtask run --disk --demo --shim "$@"

# NixOS VM test: build a disk image with the NixOS module and boot it through openboot
nixos-test:
    nix build .#checks.x86_64-linux.vm -L

# Boot from QEMU's virtual FAT folder instead of a disk image (no image tools needed)
vm-folder *args:
    cargo xtask run "$@"

# Build the ESP folder at target/esp
esp *args:
    cargo xtask esp "$@"

# Build the GPT disk image at target/disk-x86_64.img
disk *args:
    cargo xtask disk "$@"

# Follow openboot's log from the running VM
log:
    tail -F target/debugcon.log
