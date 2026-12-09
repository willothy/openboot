{
  description = "openboot: a modern graphical UEFI boot manager";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { nixpkgs, ... }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            rustup
            just
            qemu
            gptfdisk
            dosfstools
            mtools
            openssl
            sbsigntool
            python3Packages.virt-firmware
          ];
          OVMF_CODE = "${pkgs.OVMF.fd}/FV/OVMF_CODE.fd";
          OVMF_VARS = "${pkgs.OVMF.fd}/FV/OVMF_VARS.fd";
          OVMF_SB_CODE = "${pkgs.OVMFFull.fd}/FV/OVMF_CODE.fd";
          OVMF_SB_VARS = "${pkgs.OVMFFull.fd}/FV/OVMF_VARS.fd";
          SHIM_EFI = "${pkgs.shim-unsigned}/share/shim/shimx64.efi";
        };
      });
    };
}
