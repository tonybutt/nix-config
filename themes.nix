{ pkgs }:
{
  kaiju-no-8 = {
    scheme = ./modules/stylix/assets/themes/kaiju_no_8.yaml;
    wallpaper = ./modules/stylix/assets/walls/kaiju-no-8.png;
    polarity = "dark";
  };
  final-fantasy = {
    scheme = ./modules/stylix/assets/themes/final_fantasy.yaml;
    wallpaper = ./modules/stylix/assets/walls/FF.png;
    polarity = "dark";
  };
  grail = {
    scheme = ./modules/stylix/assets/themes/grail.yaml;
    wallpaper = ./modules/stylix/assets/walls/Tiberius.png;
    polarity = "dark";
  };
  dark-oxide = {
    scheme = ./modules/stylix/assets/themes/dark_oxide.yaml;
    wallpaper = ./modules/stylix/assets/walls/Igris.png;
    polarity = "dark";
  };
  catppuccin-mocha = {
    scheme = "${pkgs.base16-schemes}/share/themes/catppuccin-mocha.yaml";
    wallpaper = ./modules/stylix/assets/walls/catppuccin-mocha.png;
    polarity = "dark";
  };
  tokyo-night = {
    scheme = "${pkgs.base16-schemes}/share/themes/tokyo-night-dark.yaml";
    wallpaper = ./modules/stylix/assets/walls/tokyo-night.png;
    polarity = "dark";
  };
  ugrain = {
    scheme = ./modules/stylix/assets/themes/ugrain.yaml;
    wallpaper = ./modules/stylix/assets/walls/AI_UKRAINE.png;
    polarity = "light";
  };
  hyprland-default = {
    scheme = ./modules/stylix/assets/themes/hyprland_default.yaml;
    wallpaper = ./modules/stylix/assets/walls/hyprland-default.png;
    polarity = "dark";
  };
  pokemon-starters = {
    scheme = ./modules/stylix/assets/themes/pokemon_starters.yaml;
    wallpaper = ./modules/stylix/assets/walls/starters.png;
    polarity = "dark";
    fastfetchLogo = "pokeget";
    fastfetchLogoType = "pokeget";
  };
  everforest = {
    scheme = "${pkgs.base16-schemes}/share/themes/everforest-dark-hard.yaml";
    wallpaper = ./modules/stylix/assets/walls/everforest.png;
    polarity = "dark";
  };
}
