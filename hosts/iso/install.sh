# shellcheck disable=SC2148
#
# run-install: provision __HOSTNAME__ onto __DRIVE__.
#
# Optional NIXKEYS stick (any block device labelled NIXKEYS, e.g. vfat):
#   __HOSTNAME__/ssh_host_ed25519_key      pre-generated SSH host key (sops age identity)
#   __HOSTNAME__/ssh_host_ed25519_key.pub
#   __HOSTNAME__/sbctl/                    sbctl PKI bundle: GUID + keys/{PK,KEK,db}/*
# Anything missing is skipped. The stick is mounted read-only; files are staged
# with correct modes and copied in via disko-install --extra-files.

summary=()
host_cfg="/tmp/cfg/hosts/__HOSTNAME__/configuration.nix"
host_disks="/tmp/cfg/hosts/__HOSTNAME__/disks.nix"
work=$(mktemp -d)
keys_mnt="$work/keys"
swap_mnt="$work/swap"
stage="$work/stage"
mkdir -p "$keys_mnt" "$swap_mnt" "$stage"
luks_pass=""
secret_file=/tmp/secret.key

cleanup() {
  set +e
  mountpoint -q "$keys_mnt" && umount "$keys_mnt"
  mountpoint -q "$swap_mnt" && umount "$swap_mnt"
  if [ -e "$secret_file" ]; then
    shred -u "$secret_file" 2>/dev/null || rm -f "$secret_file"
  fi
  # Never rm -rf through a live mount
  if ! mountpoint -q "$keys_mnt" && ! mountpoint -q "$swap_mnt"; then
    rm -rf "$work"
  fi
}
trap cleanup EXIT

cp -R /iso/cfg /tmp/cfg
echo "Generating NixOS Hardware Configuration"
nixos-generate-config --dir "/tmp/cfg/hosts/__HOSTNAME__" --no-filesystems
sed -i 's|# \./hardware-configuration\.nix|./hardware-configuration.nix|' "$host_cfg"

extra_args=()

# --- 1. NIXKEYS stick ---------------------------------------------------------
echo "Looking for NIXKEYS stick"
have_sbctl=false
if [ -b /dev/disk/by-label/NIXKEYS ]; then
  mount -o ro /dev/disk/by-label/NIXKEYS "$keys_mnt"
  src="$keys_mnt/__HOSTNAME__"
  if [ -f "$src/ssh_host_ed25519_key" ] && [ -f "$src/ssh_host_ed25519_key.pub" ]; then
    install -m 0600 "$src/ssh_host_ed25519_key" "$stage/ssh_host_ed25519_key"
    install -m 0644 "$src/ssh_host_ed25519_key.pub" "$stage/ssh_host_ed25519_key.pub"
    extra_args+=(
      --extra-files "$stage/ssh_host_ed25519_key" /etc/ssh/ssh_host_ed25519_key
      --extra-files "$stage/ssh_host_ed25519_key.pub" /etc/ssh/ssh_host_ed25519_key.pub
    )
    summary+=("done: SSH host key staged from NIXKEYS")
  else
    echo "No SSH host key for __HOSTNAME__ on NIXKEYS, skipping"
    summary+=("skipped: SSH host key (not on NIXKEYS)")
  fi
  if [ -d "$src/sbctl" ]; then
    cp -r --no-preserve=mode,ownership "$src/sbctl" "$stage/sbctl"
    find "$stage/sbctl" -type d -exec chmod 0700 {} +
    find "$stage/sbctl" -type f -exec chmod 0600 {} +
    # Trailing /. so a rerun onto an existing /var/lib/sbctl does not nest sbctl/sbctl
    extra_args+=(--extra-files "$stage/sbctl/." /var/lib/sbctl)
    have_sbctl=true
    summary+=("done: sbctl keys staged from NIXKEYS")
  else
    echo "No sbctl bundle for __HOSTNAME__ on NIXKEYS, skipping"
    summary+=("skipped: sbctl keys (not on NIXKEYS)")
  fi
  umount "$keys_mnt"
else
  echo "No NIXKEYS stick found, skipping key staging"
  summary+=("skipped: NIXKEYS stick absent")
fi

if grep -Eq 'secureBoot\.enable[[:space:]]*=[[:space:]]*true' "$host_cfg" && [ "$have_sbctl" = false ]; then
  echo "ERROR: __HOSTNAME__ enables secureBoot but no sbctl keys were found." >&2
  echo "Put them at __HOSTNAME__/sbctl/ on a NIXKEYS-labelled stick and rerun;" >&2
  echo "lanzaboote's bootloader install would otherwise fail halfway." >&2
  exit 1
fi

# --- 2. LUKS passphrase (only for hosts whose disks.nix uses passwordFile) ----
if grep -q 'passwordFile' "$host_disks"; then
  while true; do
    read -rsp "LUKS passphrase: " luks_pass
    echo
    read -rsp "Repeat LUKS passphrase: " luks_pass2
    echo
    if [ -n "$luks_pass" ] && [ "$luks_pass" = "$luks_pass2" ]; then
      break
    fi
    echo "Passphrases empty or do not match, try again"
  done
  unset luks_pass2
  (
    umask 077
    printf %s "$luks_pass" >"$secret_file"
  )
  summary+=("done: LUKS passphrase set non-interactively")
else
  echo "disks.nix does not use passwordFile, disko will prompt for the passphrase"
  summary+=("skipped: LUKS passphrase prompt (disko prompts)")
fi

# --- 3. Install ---------------------------------------------------------------
install_args=(--flake "/tmp/cfg#__HOSTNAME__" --disk main __DRIVE__ --write-efi-boot-entries "${extra_args[@]}")
echo "Partitioning Drive and Installing NixOS"
disko-install "${install_args[@]}"
summary+=("done: partitioned and installed")

# --- 4. Hibernate offset ------------------------------------------------------
if grep -q 'resume-offset' "$host_cfg"; then
  echo "Computing hibernate resume offset"
  mount -o subvol=swap /dev/mapper/crypted "$swap_mnt"
  offset=$(btrfs inspect-internal map-swapfile -r "$swap_mnt/swapfile")
  umount "$swap_mnt"
  echo "$offset" >"/tmp/cfg/hosts/__HOSTNAME__/resume-offset"
  echo "Reinstalling bootloader with resume_offset=$offset"
  disko-install --mode mount "${install_args[@]}"
  summary+=("done: resume offset $offset written, bootloader reinstalled")
else
  echo "No resume-offset in host config, skipping"
  summary+=("skipped: hibernate offset")
fi

# --- 5. FIDO2 enroll ----------------------------------------------------------
fido_list=$(systemd-cryptenroll --fido2-device=list 2>&1 || true)
if [ -z "$luks_pass" ]; then
  echo "No passphrase captured (host does not use passwordFile), skipping FIDO2 enrollment"
  summary+=("skipped: FIDO2 enrollment (no passphrase)")
elif echo "$fido_list" | grep -q "/dev/"; then
  luks_dev=$(cryptsetup status crypted | awk '$1 == "device:" { print $2 }')
  echo "Enrolling FIDO2 key on $luks_dev (enter the key PIN and touch it when asked)"
  # PASSWORD is exported inside a subshell so it never lands in argv
  if (
    export PASSWORD="$luks_pass"
    systemd-cryptenroll --fido2-device=auto "$luks_dev"
  ); then
    summary+=("done: FIDO2 key enrolled")
  else
    echo "WARNING: FIDO2 enrollment failed; rerun systemd-cryptenroll later" >&2
    summary+=("FAILED (warning): FIDO2 enrollment")
  fi
else
  echo "No FIDO2 device found, skipping enrollment"
  summary+=("skipped: FIDO2 enrollment (no device)")
fi

# --- 6. Mount, copy config, user setup ----------------------------------------
echo "Mounting Filesystems"
mount -o subvol=root,compress=zstd,noatime /dev/mapper/crypted /mnt
mount -o subvol=home,compress=zstd,noatime /dev/mapper/crypted /mnt/home
mount -o subvol=nix,compress=zstd,noatime /dev/mapper/crypted /mnt/nix
mount /dev/disk/by-label/BOOT /mnt/boot

echo "Copying Configuration to Installed System"
mkdir -p /mnt/home/__USER__/nix-config
cp -R /tmp/cfg/** /mnt/home/__USER__/nix-config

echo "Setting user __USER__ password"
nixos-enter -c 'passwd __USER__'
nixos-enter -c 'chown -R __USER__:users /home/__USER__/nix-config'
nixos-enter -c 'chmod +w -R /home/__USER__/nix-config'
summary+=("done: config copied to /home/__USER__/nix-config, password set")

# --- 7. First home-manager switch ---------------------------------------------
has_hm=$(nix eval /tmp/cfg#homeConfigurations --apply 'x: x ? "__USER__@__HOSTNAME__"' 2>/dev/null || echo false)
if [ "$has_hm" = true ]; then
  echo "Activating home-manager configuration for __USER__@__HOSTNAME__"
  if [ ! -e /mnt/etc/resolv.conf ] && [ ! -L /mnt/etc/resolv.conf ]; then
    cp /etc/resolv.conf /mnt/etc/resolv.conf
  fi
  hm_script=$(
    cat <<'INNER'
set -e
export PATH=/run/current-system/sw/bin:/nix/var/nix/profiles/system/sw/bin:$PATH
nix-daemon &
daemon=$!
trap 'kill $daemon 2>/dev/null || true' EXIT
sleep 2
out=$(nix --extra-experimental-features 'nix-command flakes' build --no-link --print-out-paths "/home/__USER__/nix-config#homeConfigurations.\"__USER__@__HOSTNAME__\".activationPackage")
su - __USER__ -c "NIX_REMOTE=daemon $out/activate"
INNER
  )
  if nixos-enter -c "$hm_script"; then
    summary+=("done: home-manager activated")
  else
    echo "WARNING: home-manager activation failed; rerun it after first boot" >&2
    summary+=("FAILED (warning): home-manager activation")
  fi
else
  echo "No homeConfigurations.__USER__@__HOSTNAME__, skipping home-manager"
  summary+=("skipped: home-manager activation")
fi

# --- 8. Summary ---------------------------------------------------------------
echo
echo "=== Install summary ==="
printf ' - %s\n' "${summary[@]}"
echo
echo "Remember to commit the generated files:"
echo "  git add hosts/__HOSTNAME__/resume-offset hosts/__HOSTNAME__/hardware-configuration.nix"
