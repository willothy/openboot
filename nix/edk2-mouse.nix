# EDK2's USB mouse and tablet drivers, which OVMF doesn't include, so VMs have a pointer.
{ edk2, nasm, symlinkJoin }:
let
  driver = name: inf:
    edk2.mkDerivation "MdeModulePkg/MdeModulePkg.dsc" {
      inherit name;
      nativeBuildInputs = [ nasm ];
      buildFlags = [ "-a" "X64" "-m" inf ];
    };
in
symlinkJoin {
  name = "edk2-mouse-drivers";
  paths = [
    (driver "edk2-usb-mouse" "MdeModulePkg/Bus/Usb/UsbMouseDxe/UsbMouseDxe.inf")
    (driver "edk2-usb-tablet" "MdeModulePkg/Bus/Usb/UsbMouseAbsolutePointerDxe/UsbMouseAbsolutePointerDxe.inf")
  ];
}
