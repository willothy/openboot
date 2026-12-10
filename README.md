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
- **PNG artwork.** Icons per entry, tool icons and a background image, found
  the way rEFInd finds them, so existing rEFInd themes work. Images are scaled
  with proper filtering and drawn bare, rEFInd style (or on app-style tiles).
- **Secure Boot.** Signed with your keys or started by shim. Under shim, loaders
  and kernels signed with a MOK or vendor key are verified by shim; everything
  else goes through the firmware's own checks. Ships an SBAT section, and shows
  the Secure Boot state in the header.
- **Generations and kernel versions in a submenu.** Entries of one family (a
  BLS `sort-key`, a UKI's os-release `ID`) share one tile that boots the
  newest; Tab, F2 or Insert lists the rest, such as every NixOS generation and
  specialisation.
- **NixOS module.** `boot.loader.openboot` installs openboot and writes boot
  entries for each generation, or sits on top of lanzaboote for Secure Boot.
- **Mouse and touch.** Hover picks an entry, a version or a system action,
  a click or tap starts it, and the wheel moves through entries or versions.
  The pointer appears when the mouse moves and hides again on a key press.
- **systemd's Boot Loader Interface.** `bootctl status` and `bootctl list`
  report openboot, its ESP and the booted entry; `systemd-analyze` includes
  the time spent in it; and `bootctl set-default`, `set-oneshot`,
  `set-timeout` and `systemctl reboot --boot-loader-entry=…` /
  `--boot-loader-menu=…` choose what openboot boots next.
- **One boot screen, menu to desktop.** With the NixOS module's Plymouth
  theme, openboot leaves its loading screen up when it starts Linux and
  Plymouth carries on from that exact frame, with the same progress bar.
- **rEFInd-style extras.** Loads drivers from `drivers/` and `drivers_x64/`,
  remembers the last entry in NVRAM, and offers reboot into firmware setup,
  restart and shutdown.

## Layout

| Path | What |
| --- | --- |
| `crates/gfx` | `no_std` renderer and UI: canvas, SDF masks, text, springs, the menu scene |
| `crates/config` | `openboot.toml`, shared by openboot and its host tools |
| `crates/openboot` | The UEFI application: scanning, display, input, launching |
| `crates/install` | `openboot-install`, which the NixOS module runs to install openboot and generation entries |
| `crates/preview` | Renders UI frames to PNG on the host, for design work without a VM |
| `crates/splash` | `openboot-splash`, which renders the Plymouth theme that carries on from openboot |
| `xtask` | Build, assemble an ESP, and boot it in QEMU |
| `nix` | Packages, the NixOS module and its VM tests |
| `examples/openboot.toml` | Documented configuration |

## Hacking

```sh
nix develop          # rustup, just, qemu, OVMF and the Secure Boot tools
just                 # list recipes
just test            # host tests for the renderer
just preview         # render UI frames to PNG in target/preview, no VM needed
just vm-demo         # boot a GPT disk image in QEMU with fake loaders and sample icons
just vm-demo --res 2560x1440   # default 1920x1080; `max` for 4K
just vm-kernel /boot/vmlinuz /boot/initrd.img
just vm-sb           # Secure Boot on, test keys enrolled, plus an unsigned loader
just vm-shim         # Secure Boot through shim with MOK-signed loaders
just nixos-test      # build a NixOS disk image with the module and boot it through openboot
just log             # follow target/debugcon.log
just release         # target/x86_64-unknown-uefi/release/openboot.efi
```

Without Nix, install qemu, OVMF, gptfdisk, dosfstools and mtools and set
`OVMF_CODE`/`OVMF_VARS` if OVMF is not in a standard location. The Secure Boot
recipes also need openssl, sbsigntool and virt-firmware, plus `OVMF_SB_CODE`,
`OVMF_SB_VARS` (a Secure Boot OVMF build) and `SHIM_EFI` (an unsigned shim).

OVMF has no mouse drivers, so the dev shell also builds EDK2's USB mouse and
tablet drivers and sets `EDK2_MOUSE_DRIVERS`; the VM recipes put them in
`drivers_x64` for openboot to load. The VMs have a USB mouse and tablet.

## Installing

Copy `openboot.efi` to `\EFI\openboot\openboot.efi` on the ESP along with an
optional `openboot.toml`, then add a boot entry:

```sh
efibootmgr --create --disk /dev/nvme0n1 --part 1 --label openboot --loader '\EFI\openboot\openboot.efi'
```

### NixOS

```nix
{
  inputs.openboot.url = "github:willothy/openboot";

  outputs = { nixpkgs, openboot, ... }: {
    nixosConfigurations.host = nixpkgs.lib.nixosSystem {
      modules = [
        openboot.nixosModules.default
        {
          boot.loader.systemd-boot.enable = false;
          boot.loader.openboot = {
            enable = true;
            configurationLimit = 50;
            settings.display.accent = "#cba6f7";      # anything from openboot.toml
            extraFiles."background.png" = ./background.png;
          };
          boot.loader.efi.canTouchEfiVariables = true;
        }
      ];
    };
  };
}
```

On every `nixos-rebuild boot|switch`, openboot is installed to
`\EFI\openboot` and registered first in the boot order, and each generation and
specialisation gets a BLS entry (named and formatted like systemd-boot's, so
switching from systemd-boot is clean). They appear as one NixOS tile with the
generations in its submenu. `boot.loader.timeout` sets the countdown.

**With lanzaboote (Secure Boot):** keep `boot.lanzaboote` enabled and add
`boot.loader.openboot.enable = true`. Lanzaboote keeps building and signing a
UKI per generation; openboot is installed after it, signed with the same keys
(`boot.lanzaboote.privateKeyFile`/`publicKeyFile`), and boots those UKIs
directly, grouped into one tile. The systemd-boot that lanzaboote also installs
is hidden from the menu.

**One continuous boot screen:** set `boot.loader.openboot.plymouth.enable =
true` and give openboot your screen's resolution
(`settings.display.resolution = "2560x1440"`, or `plymouth.resolution`).
Instead of fading to black, openboot leaves its loading screen up, and a
Plymouth theme rendered by openboot's own renderer, at that resolution and
with your settings, starts on exactly that frame and keeps filling the bar
until the display manager takes over. Plymouth starts on the firmware's
framebuffer, so the bar keeps moving while the GPU driver loads, and stays
there for as long as the driver leaves it in place: switching to the driver
would mean a modeset, which blanks the screen. nvidia's driver only leaves it
in place without its own framebuffer console, so with nvidia also set
`hardware.nvidia.moduleParams.nvidia-drm.fbdev = 0`.

### Secure Boot

Either sign openboot with a key in `db`:

```sh
sbsign --key db.key --cert db.crt --output openboot.efi openboot.efi
```

or put it behind shim, as `grubx64.efi` next to a signed `shimx64.efi`, and
enroll the key you sign it with as a MOK (`mokutil --import mok.der`). When
started by shim, openboot has shim verify each loader or kernel and accepts it
if either shim or the firmware does, so MOK-signed kernels and distribution
loaders boot. Images neither trusts are refused with a clear message. Drivers
in `drivers/` must be signed as well.

## Icons

Icons are looked up in this order:

1. `icon = "path.png"` on a manual `[[entry]]`
2. a PNG beside the loader: `\EFI\fedora\grubx64.png`, `\vmlinuz-linux.png`
3. `os_<id>.png` or `<id>.png` in the icon directory (`icons/` next to
   openboot by default), with rEFInd's aliases such as `os_win.png`
4. the built-in icons: 34 OS logos from the MIT-licensed
   [Catppuccin rEFInd theme](https://github.com/catppuccin/refind) (Mocha),
   compiled in so common systems get an icon with nothing on the ESP
5. the first letter of the name

Tools use `func_reset.png`, `func_shutdown.png` and `func_firmware.png`.
`[display] background` sets a wallpaper. Copying a rEFInd theme's `icons/`
directory works as is.

## Configuration

See [`examples/openboot.toml`](examples/openboot.toml). Keys include
`timeout`, `default` (`"last"`, an index or a name), display resolution, scale,
animations and accent, scan sources, drivers, hide rules, and manual
`[[entry]]` blocks.

## License

MIT OR Apache-2.0. The bundled Inter font is under the SIL Open Font License
(`assets/fonts/OFL.txt`), and the built-in icons are MIT-licensed by Catppuccin
(`assets/icons/LICENSE`).
