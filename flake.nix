{
  description = "openboot: a modern graphical UEFI boot manager";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    # Only for the lanzaboote VM test.
    lanzaboote = {
      url = "github:nix-community/lanzaboote";
      inputs.nixpkgs.follows = "nixpkgs";
      inputs.rust-overlay.follows = "rust-overlay";
    };
  };

  outputs = { self, nixpkgs, rust-overlay, lanzaboote, ... }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system:
        f (import nixpkgs { inherit system; overlays = [ rust-overlay.overlays.default ]; }));
    in
    {
      packages = forAll (pkgs:
        let p = import ./nix/packages.nix { inherit (pkgs) lib rust-bin; inherit pkgs; };
        in p // { default = p.openboot; });

      nixosModules.default = import ./nix/module.nix { inherit self; };
      nixosModules.openboot = self.nixosModules.default;

      checks = forAll (pkgs: {
        inherit (self.packages.${pkgs.stdenv.hostPlatform.system}) openboot openboot-install openboot-splash;
      } // nixpkgs.lib.optionalAttrs (pkgs.stdenv.hostPlatform.system == "x86_64-linux") {
        vm = import ./nix/test.nix { inherit self pkgs; };
        vm-lanzaboote = import ./nix/lanzaboote-test.nix { inherit self pkgs lanzaboote; };
        vm-boot-counting = import ./nix/boot-counting-test.nix { inherit self pkgs lanzaboote; };
        vm-splash = import ./nix/splash-test.nix { inherit self pkgs; };
      });

      devShells = forAll (pkgs: {
        default = pkgs.mkShell ({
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
        } // nixpkgs.lib.optionalAttrs (pkgs.stdenv.hostPlatform.system == "x86_64-linux") {
          EDK2_MOUSE_DRIVERS = pkgs.callPackage ./nix/edk2-mouse.nix { };
        });
      });
    };
}
