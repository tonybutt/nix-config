# Secure Boot via lanzaboote (signed UKIs, keys in /var/lib/sbctl).
#
# Bootstrap order (the keys must exist before the bootloader is installed):
#   1. Install the host with modules.secureBoot.enable = false.
#   2. On the host: `sudo sbctl create-keys`.
#   3. Enable modules.secureBoot and switch to the new configuration.
#   4. `sudo sbctl verify` -- every boot file should show as signed.
#   5. Put the firmware in Setup Mode (clear/delete the Secure Boot keys).
#   6. `sudo sbctl enroll-keys --microsoft`.
#   7. Turn Secure Boot on in the firmware.
{
  config,
  lib,
  pkgs,
  inputs,
  ...
}:
let
  inherit (lib) mkEnableOption mkForce mkIf;
  cfg = config.modules.secureBoot;
in
{
  imports = [ inputs.lanzaboote.nixosModules.lanzaboote ];

  options.modules.secureBoot.enable = mkEnableOption "Secure Boot via lanzaboote (signed UKIs; keys in /var/lib/sbctl)";

  config = mkIf cfg.enable {
    assertions = [
      {
        assertion = !config.modules.grub;
        message = "modules.secureBoot: lanzaboote replaces systemd-boot and needs modules.grub = false.";
      }
    ];
    boot = {
      loader.systemd-boot.enable = mkForce false;
      lanzaboote = {
        enable = true;
        pkiBundle = "/var/lib/sbctl";
        configurationLimit = 3;
      };
    };
    environment.systemPackages = [ pkgs.sbctl ];
  };
}
