# Protectli FW4C + OPNsense — Dual-WAN Setup

Steps for installing OPNsense on the FW4C with cable as the main WAN,
Starlink as the backup, the home network on `10.10.0.0/16`, UniFi Wi-Fi,
and BGP to the gems cluster, configured through the web GUI.

Related docs:

- [gems-network-migration.md](./gems-network-migration.md): moving gems
  from `192.168.86.x` to `10.10.x`, the Cilium side of BGP, and the UniFi
  controller.
- [pihole-vs-unbound.md](./pihole-vs-unbound.md): ad blocking.
- [hosts/protectli/install-guide.md](../hosts/protectli/install-guide.md):
  the config-as-code flow. `config.xml.template` and `opnsctl.toml` still
  use `192.168.1.x` and need updating to match this plan.

Researched 2026-12-03 against OPNsense 26.7 (Community Edition) and
Cilium 1.20.

## Address plan

Everything lives in `10.10.0.0/16`, and the third number matches the
VLAN ID. gems already uses `10.244.0.0/16` for pods and `10.96.0.0/12`
(`10.96`–`10.111`) for services, so the home network stays clear of both.
Before you commit, check that your work VPN doesn't route
`10.10.0.0/16`: run `ip route` while connected.

| Network       | VLAN     | Subnet           | Gateway      | Notes                              |
| ------------- | -------- | ---------------- | ------------ | ---------------------------------- |
| LAN           | untagged | `10.10.1.0/24`   | `10.10.1.1`  | Wired devices, servers, Home Wi-Fi |
| IOT           | 20       | `10.10.20.0/24`  | `10.10.20.1` | Smart devices                      |
| GUEST         | 30       | `10.10.30.0/24`  | `10.10.30.1` | Guest Wi-Fi                        |
| WireGuard     | —        | `10.10.99.0/24`  | `10.10.99.1` | Later; remote access               |
| gems services | —        | `10.10.200.0/24` | —            | LoadBalancer IPs, learned over BGP |

How LAN addresses are split:

| Address       | Use                                                           |
| ------------- | ------------------------------------------------------------- |
| `.1`          | protectli                                                     |
| `.2`          | USW-Pro-PoE switch                                            |
| `.10`         | mantra                                                        |
| `.21`–`.23`   | gem-master-0, -1, -2                                          |
| `.31`–`.32`   | gem-worker-0, -1                                              |
| `.41`–`.42`   | U7 Pro access points (upstairs, downstairs)                   |
| `.3`–`.99`    | Other DHCP reservations                                       |
| `.100`–`.199` | DHCP pool                                                     |
| `.240`        | Kubernetes API address shared by the gems control-plane nodes |

Fixed addresses in `10.10.200.0/24`: `.10` for the Cilium gateway
(`task.abutt.dev`, `immich-lan.abutt.dev`), `.11` for the UniFi
controller.

Ports:

| Port   | Interface        | Connects to                  |
| ------ | ---------------- | ---------------------------- |
| `igb0` | WAN              | Cable modem                  |
| `igb1` | LAN + VLANs      | USW-Pro-PoE (trunk)          |
| `igb2` | STARLINK (OPT1)  | Starlink router, bypass mode |
| `igb3` | SPARE (disabled) | —                            |

## 1. Before you start

- **Hardware:** the FW4C, a USB stick of at least 1 GB, and a monitor with
  a USB keyboard.
- **Starlink:** in the Starlink app, turn on **Bypass Starlink Wi-Fi
  router**. If the Starlink router is ever factory reset, bypass is
  turned off and OPNsense loses the Starlink link until you turn it back
  on.
- **Cable modem:** if it's a modem/router combo, put it in bridge mode so
  OPNsense gets the public IP and you avoid double NAT.
- **gems:** do the "Before the cutover" steps in
  [gems-network-migration.md](./gems-network-migration.md). Moving the
  switch to the Protectli renumbers the cluster.

## 2. Get the installer and write the USB stick

Download from <https://opnsense.org/download/>: **amd64**, image type
**vga**. Check the SHA256 checksum, then write it to the stick. Double-check
the target device, because `dd` overwrites whatever drive you point it at.

```bash
bunzip2 OPNsense-*-vga-amd64.img.bz2
sudo dd if=OPNsense-*-vga-amd64.img of=/dev/sdX bs=4M status=progress conv=fsync
```

## 3. Install

1. With the FW4C powered off, plug in the USB stick, monitor and keyboard,
   then power it on.
2. Choose the USB stick from the boot menu (**F11** on AMI BIOS, **ESC**
   on coreboot/Dasharo).
3. Log in to the live system as `installer` with password `opnsense`.
4. Choose **ZFS** and pick the internal SSD as the target.
5. Set the root password, reboot, and remove the USB stick.

Don't plug in either WAN cable yet. Connect a laptop to `igb1`.

## 4. Assign interfaces and the LAN address from the console

1. **Option 1 (Assign interfaces):** WAN → `igb0`, LAN → `igb1`, OPT1 →
   `igb2`. Leave `igb3` unassigned. Skip the VLAN prompt; VLANs are set
   up in step 10.
2. **Option 2 (Set interface IP address):** choose LAN and set
   `10.10.1.1`, prefix `24`. Enable the DHCP server with the range
   `10.10.1.100`–`10.10.1.199`.
3. Renew the laptop's DHCP lease. It should get a `10.10.1.x` address.

## 5. Run the setup wizard

Browse to `https://10.10.1.1` and log in as `root`.

- Hostname `protectli`, domain `lan`.
- Timezone, plus the default NTP servers.
- **WAN:** DHCP. Leave **Block private networks** and **Block bogon
  networks** ticked.
- **LAN:** confirm `10.10.1.1/24`.
- **DNS:** leave the DNS server fields empty and keep Unbound as a
  recursive resolver (see step 9).

Then plug the cable modem into `igb0` and confirm the dashboard shows a
WAN IP.

## 6. Update

Go to **System → Firmware → Status**, apply updates, and reboot. Repeat
until it says you're up to date.

## 7. Set up the Starlink interface

1. Go to **Interfaces → [OPT1]**. Tick **Enable**, set the description to
   `STARLINK`, and set **IPv4 configuration type** to DHCP.
2. Untick **Block private networks**. Starlink hands out CGNAT addresses,
   and the dish's management page is at `192.168.100.1`, both of which
   this option would block.
3. Save, apply, and plug the Starlink router into `igb2`. The interface
   should get a `100.64.x.x` address.

To reach the dish stats page from the LAN, add a static route for
`192.168.100.1/32` via the Starlink gateway (**System → Routes →
Configuration**).

IPv6 is optional. In bypass mode Starlink can delegate a /56 over
DHCPv6-PD, but its prefix lifetimes are very short (about 5 minutes). Get
IPv4 failover working first.

## 8. Set up dual-WAN failover

Gateway groups only apply to traffic that a firewall rule sends to them.
The firewall's own traffic (Unbound, updates) needs gateway switching
instead.

1. **Gateways** (**System → Gateways → Configuration**): edit both
   gateways and give each a **Monitor IP**. Use a different public IP for
   each, and avoid IPs you also use as DNS servers. OPNsense pins each
   monitor IP to its gateway, so DNS to that IP would always go out that
   WAN.
   - `WAN_DHCP`: for example `8.8.8.8`
   - `STARLINK_DHCP`: for example `1.1.1.1`
2. **Gateway group** (**System → Gateways → Group**): create `DUAL_WAN`.
   - `WAN_DHCP` → **Tier 1**
   - `STARLINK_DHCP` → **Tier 2**
   - Trigger: **Packet Loss or High Latency**. Starlink's latency jumps
     around, so loss-only can cause flapping on the backup.
3. **Default gateway switching** (**System → Settings → General**): turn
   on **Gateway switching**. Set the gateway priorities so cable is
   preferred.
4. **LAN rules** (**Firewall → Rules → LAN**):
   - Add a pass rule at the top for destination `10.10.200.0/24` with
     **State type** set to **sloppy state** (under Advanced). LAN clients
     reach gems services through OPNsense, but the nodes are on the same
     LAN and reply to them directly. OPNsense only sees half of each
     connection, and with normal state tracking it drops the rest.
   - Below it, add a pass rule for destination `PrivateNets` (the alias
     from step 10) with no gateway set. Without it, traffic to other
     VLANs and to gems services at `10.10.200.x` would be sent out to the
     internet instead of routed internally.
   - Edit the default **LAN net → any** pass rule. Under **Advanced**,
     set **Gateway** to `DUAL_WAN`.
5. **Test:** unplug `igb0`. Within a minute the dashboard should show WAN
   as down and LAN clients should still reach the internet through
   Starlink. Plug it back in and confirm traffic returns to cable.
   Connections that were already open may stay on Starlink until they
   close.

> **Note on `opnsctl.toml`:** the repo currently puts both gateways on
> tier 1 with weights 3 and 1. That's load balancing, not failover.
> Splitting connections across cable and Starlink's CGNAT can break sites
> that expect one source IP, such as banking logins. For failover, move
> `starlink` to tier 2 there.

## 9. DNS

Keep Unbound as a recursive resolver. Without forwarding, it doesn't
depend on any upstream DNS provider, and it follows whichever WAN is
active.

- **Services → Unbound DNS → General:** enabled, **Network Interfaces**
  set to All, **Register DHCP leases** ticked so `*.lan` names resolve.
- **Host overrides:**

  | Host                   | Address        |
  | ---------------------- | -------------- |
  | `protectli.lan`        | `10.10.1.1`    |
  | `switch.lan`           | `10.10.1.2`    |
  | `mantra.lan`           | `10.10.1.10`   |
  | `unifi.lan`            | `10.10.200.11` |
  | `task.abutt.dev`       | `10.10.200.10` |
  | `immich-lan.abutt.dev` | `10.10.200.10` |

  `unifi.lan` is where new UniFi devices look for their controller. The
  two `abutt.dev` overrides let every LAN device reach the gems gateway
  directly, so atlas and kiosk no longer need their hard-coded
  `/etc/hosts` entries. They're temporary: once external-dns manages
  `abutt.dev` in Unbound, delete them, because the webhook can remove
  manual overrides in its domain (see
  [gems-network-migration.md](./gems-network-migration.md)).

- **Blocklists:** see [pihole-vs-unbound.md](./pihole-vs-unbound.md).

## 10. Wi-Fi and VLANs

OPNsense routes and firewalls between the VLANs. The USW Pro is a layer 3
switch, but leave its routing off. If the switch routed between VLANs,
that traffic would never reach OPNsense's firewall rules.

### Access points

Two U7 Pros, one per floor, cover 2,100 sq ft over two floors.

- **Upstairs:** ceiling, roughly central, such as a hallway or landing.
- **Downstairs:** ceiling, roughly central, toward the opposite end of the
  house from the upstairs AP. If there's no good ceiling spot, mount it
  high on a wall.
- Run one Ethernet cable from each AP to a switch PoE port. Every PoE
  port on the USW-Pro-PoE supplies the PoE+ the U7 Pro needs.
- Start with transmit power on Auto or Medium and let UniFi pick
  different channels for each AP.
- After setup, walk the house with the WiFiman app. Add a third AP only
  if a room stays weak.

### OPNsense

1. **Create the VLANs** (**Interfaces → Other Types → VLAN**). Parent
   `igb1`:
   - Tag `20`, description `IOT`
   - Tag `30`, description `GUEST`
2. **Assign them** (**Interfaces → Assignments**). Add both VLAN devices,
   then open each new interface:
   - Tick **Enable** and set the description (`IOT`, `GUEST`).
   - Set **IPv4 configuration type** to Static IPv4, with
     `10.10.20.1/24` and `10.10.30.1/24`.
3. **DHCP:** in the DHCP service, add a range of `.100`–`.199` for each
   network. New 26.x installs use **Services → Dnsmasq DNS & DHCP**;
   older configs use **Services → ISC DHCPv4**. Hand out the interface's
   own address (`10.10.20.1`, `10.10.30.1`) as the DNS server so the
   Unbound blocklists apply.
4. **LAN reservations:** add the reservations from the address plan,
   using each device's MAC address.
5. **Alias** (**Firewall → Aliases**): create `PrivateNets`, type
   Network(s), containing `10.0.0.0/8`, `172.16.0.0/12` and
   `192.168.0.0/16`.
6. **Firewall rules.** New interfaces block everything until you add
   rules, and rules apply top to bottom. Add these on both **IOT** and
   **GUEST**:

   | #   | Action | Source     | Destination    | Port | Gateway    | Why                                        |
   | --- | ------ | ---------- | -------------- | ---- | ---------- | ------------------------------------------ |
   | 1   | Pass   | `<if> net` | `<if> address` | 53   | default    | DNS to Unbound                             |
   | 2   | Block  | `<if> net` | `PrivateNets`  | any  | —          | No LAN, other VLANs, gems, or firewall GUI |
   | 3   | Pass   | `<if> net` | any            | any  | `DUAL_WAN` | Internet, with failover                    |

   DHCP works without a rule, because OPNsense allows it automatically
   on interfaces running a DHCP server. To let IoT reach a specific gems
   service, add a pass rule for that `10.10.200.x` address above rule 2.

   LAN needs no change. Its rules already let LAN devices reach IoT
   devices (to control a smart plug, say), and the replies are allowed
   back automatically. IoT devices can't start connections into LAN.

### UniFi (Network app)

The controller runs in gems at `10.10.200.11` (see
[gems-network-migration.md](./gems-network-migration.md)). Menu names
shift between UniFi Network versions, so look for the equivalent if these
don't match.

1. **Adopt the switch:** the old controller is gone, so factory reset the
   USW Pro (hold reset for about 10 seconds). Expect a short outage. It
   finds the controller through `unifi.lan`. If it doesn't show up, SSH
   in as `ubnt`/`ubnt` and run
   `set-inform http://10.10.200.11:8080/inform`.
2. **Networks** (**Settings → Networks**): create `IoT` (VLAN 20) and
   `Guest` (VLAN 30) as **VLAN-only** networks, or with a third-party
   gateway. UniFi must not run DHCP or routing for them. Leave the Default
   network as the untagged LAN.
3. **Switch ports:** set the port going to `igb1`, and each AP port, to
   native network **Default** and tagged VLANs **Allow All**. That's the
   default port profile.
4. **Adopt the APs:** plug in each U7 Pro. They get a LAN address, find
   the controller through `unifi.lan`, and show up for adoption.
5. **Wi-Fi networks** (**Settings → WiFi**):

   | SSID  | Network | Security  | Notes                                                                     |
   | ----- | ------- | --------- | ------------------------------------------------------------------------- |
   | Home  | Default | WPA2/WPA3 | Use your Google Wifi name and password so devices reconnect by themselves |
   | IoT   | IoT     | WPA2      | Older smart devices often only handle 2.4 GHz and WPA2                    |
   | Guest | Guest   | WPA2/WPA3 | Turn on client device isolation                                           |

### Moving off Google Wifi

1. Set up the U7 Pros and the Home SSID first, using the same name and
   password as Google Wifi. Having both running for a short time is
   fine.
2. Unplug the pucks. Devices on the Home SSID reconnect to the U7 Pros
   by themselves.
3. Move smart devices to the IoT SSID one at a time. Most need to be
   re-paired in their own app.
4. Factory reset the pucks once nothing depends on them.

**Check:** a phone on the IoT SSID should get a `10.10.20.x` address,
reach the internet, and fail to open `https://10.10.1.1`.

## 11. BGP with gems

Each gems node tells OPNsense, over BGP, which LoadBalancer IPs in
`10.10.200.0/24` it serves. OPNsense then routes clients to them. This
replaces Cilium's L2 announcements, which only work for IPs inside the
LAN subnet.

| Side          | ASN     | Address                 |
| ------------- | ------- | ----------------------- |
| OPNsense      | `64512` | `10.10.1.1`             |
| gems (Cilium) | `64513` | each node's LAN address |

The Kubernetes API (`10.10.1.240`) stays a Talos shared address on the
LAN, not BGP. It has to work before Cilium can start BGP.

1. **Install FRR:** **System → Firmware → Plugins**, install `os-frr`.
2. **Routing → General:** enable.
3. **Prefix list:** under **Routing → BGP → Prefix Lists**, create
   `GEMS-IN` that permits `10.10.200.0/24` with `le 32`. Anything else
   the cluster announces, such as a default route, gets dropped.
4. **Route map:** create `GEMS-IN` that matches the prefix list and
   permits.
5. **Routing → BGP → General:** enable, set BGP AS `64512` and router ID
   `10.10.1.1`.
6. **Neighbors:** add one per node, with remote AS `64513` and the
   `GEMS-IN` route map inbound:
   - `10.10.1.21`, `10.10.1.22`, `10.10.1.23` (masters)
   - `10.10.1.31`, `10.10.1.32` (workers)
7. **Multipath:** when several nodes announce the same service IP,
   OPNsense can split traffic across them (ECMP) if multipath is enabled.
   Look for a maximum-paths setting in the plugin. Without it, OPNsense
   uses one node per service and moves to another when that node stops
   announcing.
8. **Firewall:** the LAN rules already allow BGP (TCP 179) from the
   nodes to `10.10.1.1`. Don't open TCP 179 on IOT or GUEST.

**Asymmetric routing on the LAN:** a LAN client's traffic to
`10.10.200.x` goes through OPNsense, but the node replies to the client
directly, because they share the LAN. The sloppy-state rule from step 8
handles this. The cleaner long-term fix is to give gems its own VLAN (for
example VLAN 40, `10.10.40.0/24`). Then all traffic between clients and
gems goes through OPNsense in both directions, and you can firewall it.
Clients on IOT and GUEST don't have this problem, since they're already
on other subnets.

The Cilium side is in
[gems-network-migration.md](./gems-network-migration.md).

**Check:**

- **Routing → Diagnostics → BGP:** all five neighbors show
  _Established_.
- The routing table has a `/32` under `10.10.200.0/24` for each
  LoadBalancer service.
- From a LAN laptop, `https://immich-lan.abutt.dev` loads.

## 12. Lock it down

- **System → Settings → Administration:** keep the GUI on LAN only, use
  SSH key login only (your Yubikey SK keys), and turn on 2FA for the GUI.
- On the same page, set the **Console** options to VGA. A forum report
  from 26.7.4 said console output vanished after the first boot until
  this was set.
- Inbound port forwards only work on the cable WAN. Starlink's CGNAT
  blocks inbound IPv4.
- **System → Configuration → Backups:** download the config after each
  change, or keep the repo's template up to date.

## Sources

- [Protectli KB – How to install OPNsense on the Vault](https://kb.protectli.com/kb/how-to-install-opnsense-on-the-vault/)
- [OPNsense Docs – Initial Installation & Configuration](https://docs.opnsense.org/manual/install.html)
- [OPNsense Docs – Gateway groups / Multi WAN](https://docs.opnsense.org/manual/multiwan.html)
- [OPNsense Docs – Multi WAN how-to](https://docs.opnsense.org/manual/how-tos/multiwan.html)
- [OPNsense forum – Gateway group does not activate tier 2](https://forum.opnsense.org/index.php?topic=43799.0)
- [OPNsense forum – Dual WAN load balancing and failover](https://forum.opnsense.org/index.php?topic=31550.0)
- [OPNsense Docs – IPv6 setup](https://docs.opnsense.org/manual/ipv6.html)
- [OpenWrt forum – Starlink IPv6 prefix behaviour](https://forum.openwrt.org/t/starlink-on-openwrt-25-x-ipv6-mss-clamp-fix-bbr-and-fq-codel-optimisation-guide/247685)
- [OPNsense forum – No console access after upgrade to 26.7.4_1](https://forum.opnsense.org/index.php?topic=53016.0)
- [Google – Bridge mode](https://support.google.com/googlehome/answer/6240987?hl=en)
