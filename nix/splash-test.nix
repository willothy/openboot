# Boots through openboot with its Plymouth theme, then checks the theme puts
# exactly openboot's last frame on screen, with the bar at least as far along
# as openboot left it.
{ self, pkgs }:
pkgs.testers.runNixOSTest {
  name = "openboot-splash";
  nodes.machine = { pkgs, ... }: {
    imports = [ self.nixosModules.default ];
    virtualisation.useBootLoader = true;
    virtualisation.useEFIBoot = true;
    boot.loader.openboot.enable = true;
    boot.loader.efi.canTouchEfiVariables = true;
    boot.loader.timeout = 1;
    boot.loader.openboot.settings = {
      log = true;
      display.resolution = "1280x800";
    };
    boot.loader.openboot.plymouth.enable = true;
    # The test's serial console would make Plymouth fall back to text.
    boot.kernelParams = [ "plymouth.ignore-serial-consoles" ];
  };
  testScript = { nodes, ... }:
    let
      plymouth = nodes.machine.boot.plymouth;
      theme = "${builtins.head plymouth.themePackages}/share/plymouth/themes/openboot";
    in
    ''
      import re
      import subprocess

      magick = "${pkgs.imagemagick}/bin/magick"
      theme = "${theme}"
      script = open(f"{theme}/openboot.script").read()
      def const(name: str) -> float:
          m = re.search(rf"^{re.escape(name)} = ([0-9.]+);", script, re.M)
          assert m, f"{name} is not in the theme's script"
          return float(m.group(1))
      bar_x, bar_y, start = int(const("bar.x")), int(const("bar.y")), const("bar.start")
      bar_w, bar_h = map(int, subprocess.check_output([magick, "identify", "-format", "%w %h", f"{theme}/bar.png"]).split())
      fill = int(start * bar_w)

      def differing(a, b):
          r = subprocess.run([magick, "compare", "-metric", "AE", a, b, "null:"], capture_output=True, text=True)
          return float(r.stderr.split()[0])

      machine.start()
      machine.wait_for_unit("multi-user.target")

      machine.succeed("grep -q '^splash = true' /boot/EFI/openboot/openboot.toml")
      machine.succeed("grep -q 'Theme=openboot' /etc/plymouth/plymouthd.conf")
      boot_log = machine.succeed("cat /boot/EFI/openboot/openboot.log")
      assert "booting NixOS" in boot_log, boot_log
      assert "display 1280x800" in boot_log, boot_log

      # Bring the splash back up as it shows during boot.
      machine.succeed("systemctl stop getty@tty1.service")
      machine.succeed("systemd-run --unit=splash ${plymouth.package}/bin/plymouthd --no-daemon --mode=boot --tty=/dev/tty1")
      machine.wait_until_succeeds("${plymouth.package}/bin/plymouth --ping")
      machine.succeed("${plymouth.package}/bin/plymouth show-splash")
      machine.sleep(2)
      machine.screenshot("splash")
      shot = f"{machine.out_dir}/splash.png"

      # Everything but the bar's unfilled part is openboot's frame, pixel for pixel.
      size = subprocess.check_output([magick, "identify", "-format", "%wx%h", shot]).decode()
      assert size == "1280x800", f"screen is {size}"
      masked = lambda src, dst: subprocess.check_call([magick, src, "-fill", "black", "-draw",
          f"rectangle {bar_x + fill},{bar_y} {bar_x + bar_w - 1},{bar_y + bar_h - 1}", dst])
      masked(f"{theme}/background.png", "expected.png")
      masked(shot, "actual.png")
      subprocess.check_call([magick, "expected.png", f"{theme}/bar.png[{fill}x{bar_h}+0+0]",
          "-geometry", f"+{bar_x}+{bar_y}", "-composite", "expected.png"])
      off = differing("expected.png", "actual.png")
      assert off == 0, f"{off} pixels differ from openboot's frame"

      machine.succeed("${plymouth.package}/bin/plymouth quit")
    '';
}
