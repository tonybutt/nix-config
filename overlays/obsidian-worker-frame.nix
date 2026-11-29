# Obsidian's main process filters app:// requests by reading
# `details.frame.origin`. nixpkgs runs Obsidian on its own Electron (45), where
# requests made by web workers carry no frame, so any vault with a plugin that
# indexes in a worker (Dataview) crashes the main process with "Cannot read
# properties of undefined (reading 'origin')", and the plugin never finishes
# indexing. Let frameless (worker) requests through, as the Electron that
# Obsidian bundles did; framed requests are filtered exactly as before.
#
# --replace-fail stops the build if Obsidian changes this code, so the patch
# can't silently go stale. Drop it once Obsidian guards the frame itself.
#
# Uses overrideAttrs, so it goes after the .override overlays.
_final: prev: {
  obsidian = prev.obsidian.overrideAttrs (old: {
    preInstall = (old.preInstall or "") + ''
      asar extract resources/obsidian.asar obsidian-src
      substituteInPlace obsidian-src/main.js \
        --replace-fail 'let{frame:d,url:g}=i,C=d.origin,T=!0;' \
          'let{frame:d,url:g}=i;if(!d)return s({cancel:!1});let C=d.origin,T=!0;'
      asar pack obsidian-src resources/obsidian.asar
    '';
  });
}
