# openboot on top of lanzaboote with Secure Boot enforced. The image comes from
# lanzaboote's own test harness: on first boot systemd-boot enrolls the test
# keys. switch-to-configuration then runs the real installer, lanzaboote's and
# then openboot's, which puts openboot first in BootOrder, and the next boot has
# to go through openboot to lanzaboote's signed UKI.
{ self, pkgs, lanzaboote }:
pkgs.testers.runNixOSTest {
  name = "openboot-lanzaboote";
  globalTimeout = 15 * 60;

  nodes.machine = { config, ... }: {
    imports = [
      lanzaboote.nixosModules.lanzaboote
      "${lanzaboote}/nix/tests/lanzaboote/common/lanzaboote.nix"
      self.nixosModules.default
    ];
    lanzabooteTest.persistentRoot = true;
    boot.loader.openboot = {
      enable = true;
      settings.log = true;
    };
    environment.systemPackages = [ pkgs.efibootmgr pkgs.sbsigntool ];
    # The image's store holds only the system closure, which leaves the installer out.
    system.extraDependencies = [ config.system.build.installBootLoader ];
  };

  testScript =
    { nodes, ... }:
    (import "${lanzaboote}/nix/tests/lanzaboote/common/image-helper.nix" { inherit (nodes) machine; })
    + ''
      machine.wait_for_unit("multi-user.target")
      status = machine.succeed("bootctl status 2>&1")
      assert "Secure Boot: enabled (user)" in status, status
      assert "openboot" not in status, status

      # The script nixos-rebuild boot runs: lanzaboote's installer, then openboot's.
      # The image leaves out switch-to-configuration, so call it directly.
      machine.succeed("${nodes.machine.system.build.installBootLoader} /run/current-system >&2")
      machine.succeed("test -s /boot/EFI/openboot/openbootx64.efi")
      machine.succeed("sbverify --cert /var/lib/lanzaboote-test-fixture/keys/db/db.pem /boot/EFI/openboot/openbootx64.efi")
      order = machine.succeed("efibootmgr")
      print(order)
      first = order.split("BootOrder: ")[1].split(",")[0].strip()
      assert f"Boot{first}* openboot" in order, order

      machine.reboot()
      machine.wait_for_unit("multi-user.target")

      # Booted by openboot, with Secure Boot still enforced, into lanzaboote's UKI.
      status = machine.succeed("bootctl status 2>&1")
      print(status)
      assert "Secure Boot: enabled (user)" in status, status
      assert "Product: openboot" in status, status
      assert "Current Entry: nixos-generation-1-" in status, status
      boot_log = machine.succeed("cat /boot/EFI/openboot/openboot.log")
      assert "secure boot: enabled" in boot_log, boot_log
      # The title is the distribution alone; the kernel and generation go in the version.
      assert "booting NixOS (" in boot_log, boot_log
    '';
}
