# nix-config

Personal NixOS and Home Manager configuration flake.

## Usage

### Rebuild System

```sh
nh os switch . -H <hostname>
```

Hostnames: `tiberius`, `atlas`, `lapnix`, `mantra`

### Rebuild Home

```sh
nh home switch . -c <username>
```

Use `<username>@<hostname>` for host-specific home configs (e.g., `anthony@lapnix`).

### Update Inputs

```sh
nix flake update
```

Then rebuild system and home to apply updates.

### Format & Check

```sh
nix fmt              # Format all files
nix flake check      # Validate flake and run pre-commit hooks
```

## Structure

```
flake.nix                 # Entry point: inputs, outputs, host definitions
├── hosts/<hostname>/     # Per-machine NixOS config
│   ├── configuration.nix # System config
│   ├── disks.nix         # Disko disk layout
│   └── home-overrides.nix # Optional host-specific home overrides
├── home/home.nix         # Home Manager entry (imports modules/hm)
└── modules/
    ├── hm/               # Home Manager modules (user programs, shell, wm)
    ├── nixos/            # NixOS modules (system packages, services)
    └── stylix/           # Theming
```

## Adding a New Host

1. Create `hosts/<hostname>/configuration.nix` importing `../../modules/nixos`
2. Create `hosts/<hostname>/disks.nix` with disko disk layout
3. Add nixosConfiguration in `flake.nix`:

```nix
<hostname> = nixpkgs.lib.nixosSystem {
  inherit pkgs system;
  specialArgs = { inherit user inputs hyprland; };
  modules = [
    ./hosts/<hostname>/configuration.nix
    stylix.nixosModules.stylix
    disko.nixosModules.disko
  ];
};
```

4. Optionally add host-specific homeConfiguration with overrides

## Adding a New Theme

### Using a community base16 scheme

1. Find the scheme name from [base16-schemes](https://github.com/tinted-theming/schemes/tree/spec-0.11/base16) (e.g., `dracula`)
2. Add a wallpaper image to `modules/stylix/assets/walls/`
3. Add an entry to `themes.nix`:

```nix
dracula = {
  scheme = "${pkgs.base16-schemes}/share/themes/dracula.yaml";
  wallpaper = ./modules/stylix/assets/walls/dracula.png;
};
```

### Using a custom scheme

1. Create a base16 YAML file in `modules/stylix/assets/themes/` with all 16 colors (`base00`–`base0F`):

```yaml
scheme: "My Theme"
author: "Your Name"
base00: "1a1b26" # background (darkest)
base01: "1f2233" # lighter background (status bars)
base02: "292e42" # selection background
base03: "444b6a" # comments, inactive borders
base04: "787c99" # subdued UI text
base05: "a9b1d6" # default foreground
base06: "cbccd1" # light foreground
base07: "d5d6db" # lightest foreground
base08: "f7768e" # red — errors, danger
base09: "ff9e64" # orange — warnings, constants
base0A: "e0af68" # yellow — caution, search highlights
base0B: "9ece6a" # green — success, strings
base0C: "7dcfff" # cyan — info, links
base0D: "7aa2f7" # blue — primary accent, functions
base0E: "bb9af7" # purple — secondary accent, keywords
base0F: "c0caf5" # tertiary accent
```

2. Add a wallpaper image to `modules/stylix/assets/walls/`
3. Add an entry to `themes.nix`:

```nix
my-theme = {
  scheme = ./modules/stylix/assets/themes/my_theme.yaml;
  wallpaper = ./modules/stylix/assets/walls/my-theme.png;
};
```

### After adding

Rebuild home (`rbh`) and the new theme will be available via `theme-switch <name>` and in the application launcher.

## Fresh Install

### Modify the with your machine's name [flake](./flake.nix)

Update your user information

```nix
  user = {
    name = "anthony";
    fullName = "Anthony Butt";
    email = "abutt@tiberius.com";
    signingkey = "~/.ssh/id_ed25519_sk.pub";
  };
```

Update the nixosConfigurations block with just your machine and iso

```nix
nixosConfigurations = {
<YOUR_CHOSEN_HOSTNAME> = nixpkgs.lib.nixosSystem {
          inherit pkgs system;
          specialArgs = {
            inherit user inputs hyprland;
          };
          modules = [
            nixos-hardware.nixosModules.dell-precision-3490-intel
            nixos-hardware.nixosModules.common-gpu-intel
            ./hosts/tiberius/configuration.nix
            stylix.nixosModules.stylix
            disko.nixosModules.disko
          ];
        };
        # Minimal Installation ISO.
        iso = nixpkgs.lib.nixosSystem {
          inherit pkgs system;
          specialArgs = {
            inherit user;
          };

          modules = [
            ./hosts/iso/configuration.nix
          ];
        };
      };
```

### Create ISO

```sh
HOSTNAME=YOUR_CHOSEN_HOSTNAME nix run nixpkgs#nixos-generators -- --format iso --flake .#iso -o result
# X is not your usbs location. Use lsblk to find the usb you want to write to.
# The iso gets sent to the result folder
sudo dd if=path_to_generated_iso of=/dev/sdX bs=4M status=progress conv=fdatasync
```

### Keys stick (NIXKEYS)

`run-install` copies each host's pre-generated secrets from a USB stick labelled
`NIXKEYS`, so sops can decrypt and lanzaboote can sign from the first boot:

```
NIXKEYS/
  <host>/ssh_host_ed25519_key       # SSH host key = the host's sops age identity
  <host>/ssh_host_ed25519_key.pub
  <host>/sbctl/                     # Secure Boot PKI: GUID + keys/{PK,KEK,db}/*
```

Every host gets its own keys. Anything missing is skipped, but a host with
`secureBoot.enable = true` aborts early without its `sbctl/` folder.

The stick holds every host's private keys, so it is built like the backup drive
in [drduh's YubiKey Guide](https://github.com/drduh/YubiKey-Guide#backup-keys):
an encrypted (LUKS) partition for secrets plus a small plain partition for
public keys, made on an offline machine, with at least two copies kept in
separate places.

#### Generate keys offline

Boot an offline live system, e.g. drduh's NixOS image (networking is disabled):

```sh
nix build github:drduh/YubiKey-Guide?dir=nix#nixosConfigurations.yubikeyLive.x86_64-linux.config.system.build.isoImage
```

Generate a passphrase for the LUKS volume (drduh's method: uppercase letters and
digits without look-alike characters, in groups of four, easy to write down).
Keep it on paper, stored apart from the sticks:

```sh
LC_ALL=C tr -dc "A-Z3-9" < /dev/urandom | tr -d "IOUS5" | head -c ${PASS_LENGTH:-24} | fold -w ${PASS_GROUPSIZE:-4} | paste -sd ${PASS_DELIMITER:--} -
```

Create the host keys (replace `<host>`):

```sh
mkdir -p keys/<host>
ssh-keygen -t ed25519 -N "" -C "root@<host>" -f keys/<host>/ssh_host_ed25519_key
sudo sbctl create-keys && sudo cp -r /var/lib/sbctl keys/<host>/sbctl
nix-shell -p ssh-to-age --run 'ssh-to-age < keys/<host>/ssh_host_ed25519_key.pub'
```

Add the printed age key to `.sops.yaml`, then re-encrypt the secrets for it on a
machine that can already decrypt them:

```sh
sops updatekeys secrets/secrets.yaml
```

#### Prepare the stick

Check the device with `lsblk` first: this wipes `/dev/sdX`.

```sh
sudo dd if=/dev/zero of=/dev/sdX bs=4M count=1
# fdisk: g (GPT), n +64M (secrets), n +20M (public), w
sudo fdisk /dev/sdX

printf '%s' "$LUKS_PASS" | sudo cryptsetup -q luksFormat --label NIXKEYS-LUKS /dev/sdX1
printf '%s' "$LUKS_PASS" | sudo cryptsetup -q luksOpen /dev/sdX1 nixkeys
sudo mkfs.ext2 -L NIXKEYS /dev/mapper/nixkeys
sudo mount /dev/mapper/nixkeys /mnt
sudo cp -a keys/. /mnt/
sudo umount /mnt && sudo cryptsetup luksClose nixkeys

sudo mkfs.ext2 -L NIXKEYS-PUB /dev/sdX2
sudo mount /dev/sdX2 /mnt
(cd keys && sudo cp --parents */ssh_host_ed25519_key.pub /mnt/)
sudo chmod -R a-w /mnt/* && sudo umount /mnt
```

Repeat for a second stick, and wipe `keys/` when done (it lives in RAM on the
live system).

The LUKS partition is labelled `NIXKEYS-LUKS`; the filesystem inside it is
`NIXKEYS`, which is what `run-install` looks for once the stick is unlocked.

### Install

Boot from ISO, then:

connect to wifi if not on ethernet:

```sh
sudo nmcli device wifi connect "YourSSID" password "YourPassword"
```

If the host has keys on an encrypted NIXKEYS stick, unlock it first so
`run-install` can find it:

```sh
sudo cryptsetup open /dev/disk/by-label/NIXKEYS-LUKS nixkeys
```

```sh
sudo run-install
```

---

## Exported Modules

### Claude Cognitive

Home Manager module for [claude-cognitive](https://github.com/GMaN1911/claude-cognitive) - persistent working memory for Claude Code.

**Add to your flake:**

```nix
inputs.abutt-nix-config.url = "github:abutt/nix-config";
```

**Enable in home configuration:**

```nix
modules = [
  abutt-nix-config.homeModules.claude-cognitive
  { modules.ai.claude-cognitive.enable = true; }
];
```

**Initialize per-project:**

```sh
cd /path/to/project && claude-cognitive-init
```
