{
  config,
  inputs,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.modules.watchman;
  inherit (lib) mkEnableOption mkIf;
  watchman = lib.getExe config.services.watchman.package;
in
{
  imports = [ inputs.watchman.homeManagerModules.default ];

  options.modules.watchman.enable = mkEnableOption "Watchman Forgejo PR review daemon and its waybar status";

  config = mkIf cfg.enable {
    programs.waybar.settings.mainBar = {
      modules-right = lib.mkBefore [ "custom/watchman" ];
      "custom/watchman" = {
        exec = "${watchman} waybar";
        return-type = "json";
        interval = 30;
        format = "watchman {}";
        on-click = "${lib.getExe pkgs.kitty} --class watchman -e ${watchman} tui";
      };
    };

    programs.waybar.style = lib.mkAfter ''
      #custom-watchman {
        margin: 0 4px;
      }

      #custom-watchman.idle,
      #custom-watchman.ready {
        color: @base0B;
      }

      #custom-watchman.failed {
        color: @base0A;
      }

      #custom-watchman.error {
        color: @base08;
      }
    '';

    services.watchman = {
      enable = true;
      settings = {
        forgejo_url = "https://code.grail.tiberius.com";
        # Declared as sops secrets in the enabling host's configuration.nix
        token_file = "/run/secrets/watchman-forgejo-token";
        approver_token_file = "/run/secrets/watchman-approver-token";
        review_skills = [
          "rfd-check"
          "pr-check"
          "watchman-standards"
          "rust-backend-pr"
          "go-backend-pr"
          "frontend-pr"
          "test-check"
          "coding-standards-go"
          "coding-standards-rust"
          "coding-standards-core"
        ];
        ignored_authors = [ "renovate-bot" ];
        rfd_repo = "grail/rfd";
        stale_days = 14;
        lgtm_image_url = "https://code.grail.tiberius.com/attachments/def02d24-2f31-45c3-b071-ab4261bf60f1";
        repos = [
          {
            name = "grail/home";
            generated = [ "**/*.gen.*" ];
          }
        ];
        orgs = [ { name = "grail"; } ];
      };
    };

    # The tokens are decrypted by the system sops into /run/secrets, so a
    # rotation leaves this unit unchanged; key the restart to the encrypted
    # file so switching picks up the new token
    systemd.user.services.watchman.Unit.X-Restart-Triggers = [ "${../../secrets/secrets.yaml}" ];
  };
}
