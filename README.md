# openboot

A modern graphical UEFI boot manager written in Rust. It keeps what makes
rEFInd great (automatic discovery of everything bootable, filesystem drivers,
zero-config dual boot) and pairs it with a smooth, resolution-independent UI.

- **Native resolution.** Picks the panel's EDID mode and scales the UI from the
  vertical resolution, so 4K looks as sharp as 1080p.
- **Animated UI.** Spring-driven selection, an intro, crossfading labels, a
  countdown, and a boot hand-off with a **real** progress bar (the image is read
  in chunks while the UI keeps animating) before fading to black.
- **Fast on firmware.** A software renderer that uses integer math per frame
  (the x86_64 UEFI target is soft-float), with damage tracking so only changed
  regions are repainted and presented.
- **Finds everything.** Boot Loader Specification entries, unified kernel images
  (named from `.osrel`), shim/GRUB/systemd-boot and other vendor loaders,
  Windows, macOS, UEFI shells, and EFI-stub kernels with automatic
  initrd/microcode detection, `refind_linux.conf` support and fstab root
  detection.
- **rEFInd-style extras.** Loads drivers from `drivers/` and `drivers_x64/`,
  remembers the last entry in NVRAM, and offers reboot into firmware setup,
  restart and shutdown.

## Layout

| Path | What |
| --- | --- |
| `crates/gfx` | `no_std` renderer and UI: canvas, SDF masks, text, springs, the menu scene |
| `crates/openboot` | The UEFI application: scanning, config, display, input, launching |
| `crates/preview` | Renders UI frames to PNG on the host, for design work without a VM |
| `xtask` | Build, assemble an ESP, and boot it in QEMU |
| `examples/openboot.toml` | Documented configuration |

## Hacking

```sh
nix develop                       # rustup, qemu, and OVMF paths (or set OVMF_CODE/OVMF_VARS)
cargo test                        # host tests for the renderer
cargo run -p openboot-preview     # writes PNG frames to target/preview
cargo xtask run --demo            # boot in QEMU with some fake loaders
cargo xtask run --kernel /path/to/bzImage --initrd /path/to/initrd
cargo xtask build --release       # target/x86_64-unknown-uefi/release/openboot.efi
```

`cargo xtask run` logs to `target/debugcon.log`.

## Installing

Copy `openboot.efi` to `\EFI\openboot\openboot.efi` on the ESP along with an
optional `openboot.toml`, then add a boot entry:

```sh
efibootmgr --create --disk /dev/nvme0n1 --part 1 --label openboot --loader '\EFI\openboot\openboot.efi'
```

Secure Boot: sign `openboot.efi` with your own keys or chain it from shim.
Images are loaded through the firmware's `LoadImage`, so the normal
verification policy applies to everything openboot starts.

## Configuration

See [`examples/openboot.toml`](examples/openboot.toml). Keys include
`timeout`, `default` (`"last"`, an index or a name), display resolution, scale,
animations and accent, scan sources, drivers, hide rules, and manual
`[[entry]]` blocks.

## License

MIT OR Apache-2.0. The bundled Inter font is under the SIL Open Font License
(`assets/fonts/OFL.txt`).
