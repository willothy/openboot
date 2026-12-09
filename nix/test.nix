# Boots a NixOS VM through openboot: the image is built with openboot-install,
# OVMF starts openboot, and openboot boots the generation's BLS entry.
{ self, pkgs }:
pkgs.testers.runNixOSTest {
  name = "openboot";
  nodes.machine = { pkgs, ... }: {
    imports = [ self.nixosModules.default ];
    virtualisation.useBootLoader = true;
    virtualisation.useEFIBoot = true;
    boot.loader.openboot.enable = true;
    boot.loader.efi.canTouchEfiVariables = true;
    boot.loader.timeout = 1;
    boot.loader.openboot.settings.log = true;
    environment.systemPackages = [ pkgs.efibootmgr ];
  };
  testScript = ''
    machine.start()
    machine.wait_for_unit("multi-user.target")

    machine.succeed("test -f /boot/EFI/openboot/openbootx64.efi")
    machine.succeed("grep -q '^timeout = 1' /boot/EFI/openboot/openboot.toml")
    entry = machine.succeed("cat /boot/loader/entries/nixos-generation-1.conf")
    assert "sort-key nixos" in entry, entry
    assert "title NixOS (Generation 1 " in entry, entry

    # openboot wrote its log before booting, so it was the boot manager that started this kernel.
    boot_log = machine.succeed("cat /boot/EFI/openboot/openboot.log")
    assert "booting NixOS" in boot_log, boot_log
    machine.succeed("grep -q 'init=' /proc/cmdline")
  '';
}
