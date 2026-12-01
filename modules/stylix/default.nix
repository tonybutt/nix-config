{
  pkgs,
  config,
  options,
  lib,
  ...
}:
let
  cfg = config.modules.themes;
  inherit (lib)
    mkIf
    mkEnableOption
    mkOption
    types
    ;
in
{
  options = {
    modules.themes.enable = mkEnableOption "Enable Stylix theme" // {
      default = true;
    };
    modules.themes.theme = mkOption {
      type = types.either types.str types.path;
      description = "Path to base16 YAML theme file";
      example = ''
        ./assets/themes/grail.yaml
        $${pkgs.base16-schemes}/share/themes/material-darker.yaml
      '';
    };
    modules.themes.wallpaper = mkOption {
      type = types.path;
      description = "Path to wallpaper image";
      example = ''
        ./path/to/wallpaper.png
        ~/Wallpapers/Eric.png
      '';
    };
    modules.themes.fastfetchLogo = mkOption {
      type = types.nullOr (types.either types.str types.path);
      default = null;
      description = "Custom fastfetch logo source. Path to a file or inline data string. Null uses built-in NixOS logo.";
    };
    modules.themes.fastfetchLogoType = mkOption {
      type = types.nullOr types.str;
      default = null;
      description = "Fastfetch logo type (e.g. 'data', 'file-raw'). Null auto-detects.";
    };
    modules.themes.polarity = mkOption {
      type = types.enum [
        "dark"
        "light"
      ];
      default = "dark";
      description = "Whether the theme is dark or light, used to pick contrasting UI colors";
    };
  };
  config = mkIf cfg.enable {
    stylix = {
      targets.gnome.enable = false;
      # Launcher is fuzzel; the rofi target sets the renamed programs.rofi.font
      # even with rofi disabled.
      targets.rofi.enable = false;
      enable = true;
      # nixos-unstable moved to 27.05 before Stylix master left 26.11. Silence
      # only that exact pairing so the check returns on its own once Stylix
      # bumps, or if the versions drift apart some other way.
      enableReleaseChecks = !(config.stylix.release == "26.11" && lib.trivial.release == "27.05");
      fonts =
        let
          font = {
            package = pkgs.open-sans;
            name = "Open Sans";
          };
          mono = {
            package = pkgs.nerd-fonts.fira-code;
            name = "FiraCode Nerd Font Mono";
          };
        in
        {
          serif = font;
          sansSerif = font;
          monospace = mono;
          emoji = {
            package = pkgs.nerd-fonts.symbols-only;
            name = "Symbols Nerd Font Mono";
          };

          sizes = {
            desktop = 14;
            popups = 10;
          };
        };
      image = cfg.wallpaper;
      base16Scheme = cfg.theme;
      polarity = cfg.polarity;
      opacity = {
        terminal = 0.65;
      };
    }
    // lib.optionalAttrs (options.stylix.targets or { } ? kmscon) {
      targets.kmscon.enable = false;
    };
  };
}
