{
  pkgs,
  ...
}:
{
  imports = [
    # Generated automatically during install (uncommented by run-install)
    # ./hardware-configuration.nix
    ./disks.nix
    ../../modules/nixos
  ];

  # Hibernation support — after install, get offset with:
  # sudo btrfs inspect-internal map-swapfile -r /.swapvol/swapfile
  # then uncomment the resume_offset kernel param below with that value.
  boot.resumeDevice = "/dev/mapper/crypted";
  # boot.kernelParams = [ "resume_offset=0" ];

  # Unlock the LUKS root with an enrolled FIDO2 key (systemd-cryptenroll),
  # falling back to the passphrase prompt when no key answers within 15 s.
  boot.initrd.luks.devices.crypted.crypttabExtraOpts = [
    "fido2-device=auto"
    "token-timeout=15"
  ];

  # Build aarch64 closures (Raspberry Pi kiosk image) via QEMU emulation
  boot.binfmt.emulatedSystems = [ "aarch64-linux" ];

  modules = {
    hostName = "galahad";
    grub = false;
    laptop = true;
    # Needs the sbctl keys in /var/lib/sbctl before the first switch
    # (copied in during install, or `sudo sbctl create-keys`), or the
    # bootloader install fails. The installer ISO still installs with
    # plain systemd-boot.
    secureBoot.enable = true;
    # Host key pre-generated off-machine (age1jphmzu8a...) and copied to
    # /etc/ssh during install, so sops can decrypt from the first boot.
    sops.enable = true;
    ssh.enable = true;
  };

  fonts.packages = [
    pkgs.nerd-fonts.jetbrains-mono
    pkgs.font-awesome
    pkgs.material-icons
    # Microsoft fonts so LibreOffice lays out Office documents with their
    # intended metrics: corefonts (Arial, Times New Roman, Verdana, ...) and
    # vista-fonts (Calibri, Cambria, Consolas, ...)
    pkgs.corefonts
    pkgs.vista-fonts
  ];

  services.fwupd.enable = true;
  # Authorize Thunderbolt PCIe tunnels (dock Ethernet etc.) under "user" security
  services.hardware.bolt.enable = true;

  # Turn Wi-Fi off while a wired (en*) link is up, back on when it drops
  networking.networkmanager.dispatcherScripts = [
    {
      type = "basic";
      source = pkgs.writeShellScript "wifi-wired-toggle" ''
        iface="$1"
        action="$2"
        case "$iface" in en*) ;; *) exit 0 ;; esac
        case "$action" in up | down) ;; *) exit 0 ;; esac

        nmcli=${pkgs.networkmanager}/bin/nmcli
        if $nmcli -t -f DEVICE,STATE device | ${pkgs.gnugrep}/bin/grep -q '^en[^:]*:connected$'; then
          $nmcli radio wifi off
        else
          $nmcli radio wifi on
        fi
      '';
    }
  ];

  hardware.keyboard.zsa.enable = true;

  system.stateVersion = "27.05";
}
