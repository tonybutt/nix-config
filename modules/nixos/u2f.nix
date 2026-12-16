# FIDO2 (YubiKey) as a second factor for every PAM login: password + touch.
#
# This is deliberately 2FA (control = "required") rather than passwordless
# ("sufficient"): gnome-keyring is unlocked from the login password, so a
# touch-only login would leave the keyring locked.
#
# Registering a key (public key handle + public key, safe to commit):
#   pamu2fcfg -o pam://anthony -i pam://anthony -u anthony
# Append `-n` for each additional key (omits the user prefix), then paste the
# output into the let-bound key strings below.
#
# Recovery: with control = "required" a missing/lost key blocks login. Boot a
# generation from before u2f was enabled via the boot menu. Keep both
# YubiKeys registered so one can be lost.
{
  config,
  lib,
  pkgs,
  user,
  ...
}:
let
  inherit (lib) mkEnableOption mkIf;
  cfg = config.modules.u2f;

  # YubiKey A
  yubiKeyA = "YZbwmd1JgsP5KR4btmqJTVVClakRvSjI94JWW+lZg54wB27KrZz3wcjg0M0SJ9OEMmTyvvE+PXs+gtr3M4hetQ==,R1ggUAT6b2vd8c8dsWjYPfFFglmj1uMFGCO1BVEfTY6eMsMXB0cYMHDJlQuwWzr3kNvGNm2n0yRlw1KxVmTUxQ==,es256,+presence";
  # YubiKey B
  yubiKeyB = "J5aK4M8SvMh+1reFnjGNDj6LaS+QStBbWESq3BxxSaAHArgR/aO6CnOUq5F3E0EMxv9FK0mJs/wxw8r7mdfqBA==,KTH4/N2xzQ4H4fCeUEN15Tqc2xIwwNnuCy0KiBMmc7/uNmhK20w5bjbAy+h/U1XCe0NeaN5UNmSmLIa/KVNcVA==,es256,+presence";
in
{
  options.modules.u2f.enable = mkEnableOption "FIDO2 (YubiKey) second factor for PAM logins";

  config = mkIf cfg.enable {
    security.pam.u2f = {
      enable = true;
      control = "required";
      settings = {
        cue = true;
        # hyprlock only displays PAM info messages containing "Place your finger"
        # (meant for pam_fprintd) and only logs the default "Please touch the
        # device.", so this wording makes the touch prompt show on the lock screen.
        cue_prompt = "Place your finger on the YubiKey";
        origin = "pam://anthony";
        appid = "pam://anthony";
        authfile = pkgs.writeText "u2f-keys" (
          lib.concatStringsSep ":" [
            user.username
            yubiKeyA
            yubiKeyB
          ]
        );
      };
    };
  };
}
