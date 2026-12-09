{ lib, pkgs, rust-bin }:
let
  efiArch = {
    x86_64-linux = { target = "x86_64-unknown-uefi"; suffix = "x64"; };
    aarch64-linux = { target = "aarch64-unknown-uefi"; suffix = "aa64"; };
  }.${pkgs.stdenv.hostPlatform.system};

  toolchain = rust-bin.fromRustupToolchainFile ../rust-toolchain.toml;
  rustPlatform = pkgs.makeRustPlatform { cargo = toolchain; rustc = toolchain; };

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../.cargo
      ../assets
      ../crates
      ../xtask
    ];
  };

  version = (lib.importTOML ../Cargo.toml).workspace.package.version;
in
{
  openboot = rustPlatform.buildRustPackage {
    pname = "openboot";
    inherit version src;
    cargoLock.lockFile = ../Cargo.lock;

    buildPhase = ''
      runHook preBuild
      cargo build --release --frozen -p openboot --target ${efiArch.target}
      runHook postBuild
    '';
    installPhase = ''
      runHook preInstall
      install -Dm444 target/${efiArch.target}/release/openboot.efi $out/share/openboot/openboot${efiArch.suffix}.efi
      runHook postInstall
    '';
    # cargo-auditable embeds an ELF object, which the PE/COFF linker rejects.
    auditable = false;
    doCheck = false;
    dontFixup = true;

    passthru = { inherit (efiArch) suffix; efi = "share/openboot/openboot${efiArch.suffix}.efi"; };

    meta = {
      description = "A modern graphical UEFI boot manager";
      license = with lib.licenses; [ mit asl20 ];
      platforms = [ "x86_64-linux" "aarch64-linux" ];
    };
  };

  openboot-splash = rustPlatform.buildRustPackage {
    pname = "openboot-splash";
    inherit version src;
    cargoLock.lockFile = ../Cargo.lock;
    cargoBuildFlags = [ "-p" "openboot-splash" ];
    cargoTestFlags = [ "-p" "openboot-splash" ];

    meta = {
      description = "Renders a Plymouth theme that carries on from openboot's loading screen";
      license = with lib.licenses; [ mit asl20 ];
      mainProgram = "openboot-splash";
    };
  };

  openboot-install = rustPlatform.buildRustPackage {
    pname = "openboot-install";
    inherit version src;
    cargoLock.lockFile = ../Cargo.lock;
    cargoBuildFlags = [ "-p" "openboot-install" ];
    cargoTestFlags = [ "-p" "openboot-install" ];

    nativeBuildInputs = [ pkgs.makeWrapper ];
    postInstall = ''
      wrapProgram $out/bin/openboot-install --prefix PATH : ${lib.makeBinPath [ pkgs.efibootmgr pkgs.sbsigntool pkgs.util-linux pkgs.coreutils ]}
    '';

    meta = {
      description = "Installs openboot and NixOS boot entries to an EFI system partition";
      license = with lib.licenses; [ mit asl20 ];
      mainProgram = "openboot-install";
    };
  };
}
