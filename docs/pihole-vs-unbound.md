# Pi-hole vs Unbound Blocklists

**Recommendation:** stay with Unbound blocklists on the Protectli unless
you specifically want Pi-hole's dashboard and per-device controls. If you
do, run Pi-hole on mantra, not on the firewall.

Unbound blocklists are already turned on in
`hosts/protectli/opnsctl.toml` (StevenBlack plus two Disconnect lists).
They block ads the same way Pi-hole does, by answering DNS lookups for
listed domains with nothing, and they need no extra machine.

Researched 2026-12-03 against OPNsense 26.7 and Pi-hole v6 (FTL 6.6).

## Why Pi-hole can't run on the Protectli directly

OPNsense is built on FreeBSD, and Pi-hole only supports Linux. Running
both on the FW4C would mean installing Proxmox, running OPNsense as a VM
with the NICs passed through, and putting Pi-hole in a Linux container.
That replaces the bare-metal install and config-USB import in
`install-guide.md`, and the J3710 has little spare CPU for it.

## Comparison

|                                       | Unbound blocklists (OPNsense)                                                                                                | Pi-hole                                                    |
| ------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------- |
| Where it runs                         | On the firewall, built in                                                                                                    | A separate Linux host (mantra)                             |
| Extra hardware or services            | None                                                                                                                         | One more service to run and update                         |
| Config in this repo                   | Already in `opnsctl.toml`                                                                                                    | NixOS module on mantra                                     |
| Blocklists                            | URL lists plus built-in presets                                                                                              | URL lists ("gravity"), large community catalogue           |
| Allow/block single domains            | Yes, in the Unbound GUI                                                                                                      | Yes, plus regex, from the dashboard                        |
| Different rules per device or network | Per source network (subnet/VLAN)                                                                                             | Per client (IP or MAC) and client groups                   |
| Query log                             | Reporting → Unbound DNS, with client IPs                                                                                     | Full searchable log per client                             |
| Dashboard                             | Basic stats page                                                                                                             | Dedicated dashboard with top clients and domains           |
| Pause blocking for a few minutes      | No quick toggle                                                                                                              | One click, with a timer                                    |
| If the host goes down                 | DNS fails only if the firewall fails, and then nothing works anyway                                                          | DNS fails for the whole LAN unless clients have a fallback |
| Dual-WAN                              | Follows the active WAN                                                                                                       | Forwards to Unbound, which follows the active WAN          |
| Recursive resolution                  | Yes                                                                                                                          | No, it forwards upstream (here, to Unbound)                |
| external-dns from gems                | Community webhook ([crutonjohn](https://github.com/crutonjohn/external-dns-opnsense-webhook), v1.0.0, labelled experimental) | Built-in `pihole` provider, using Pi-hole v6's API         |

Both can get records from gems through external-dns. Pi-hole's provider
ships with external-dns itself. Unbound's is a separately maintained
webhook, but it does keep records on the firewall, which every network
already uses for DNS. Setup is in
[gems-network-migration.md](./gems-network-migration.md).

## When Pi-hole is worth it

- You want to see exactly which device is making which lookups, in a
  friendlier UI than OPNsense's reports.
- You want different blocking for different devices on the same subnet,
  such as kids' devices or a TV. Unbound only separates by network, so
  you'd need VLANs.
- You often need to pause blocking briefly to get a site working.

If none of these matter, Pi-hole adds a second DNS box to keep running
for little gain.

## If you go with Pi-hole on mantra

DNS path: client → Pi-hole on mantra (`10.10.1.10`) → Unbound on the
Protectli → internet.

1. **Install on mantra** with the NixOS Pi-hole modules
   (`services.pihole-ftl` and `services.pihole-web`, in nixpkgs since
   25.05). Set the upstream DNS server to `10.10.1.1` so Unbound still
   does recursion and `*.lan` names keep working.
2. **Point clients at it** in the LAN DHCP settings by setting
   DNS server `10.10.1.10`. Don't add `10.10.1.1` as a second server.
   Clients pick between DNS servers freely, so some lookups would skip
   Pi-hole.
3. **Turn off the Unbound blocklists** (`[dns.blocklists] enabled =
false`) so you don't block twice and can tell which layer blocked a
   domain.
4. **Catch hard-coded DNS** with a port-forward rule on LAN that sends
   any port 53 traffic not going to mantra over to `10.10.1.10`. Some
   devices, such as Chromecasts, ignore DHCP DNS. DNS-over-HTTPS can't be
   caught this way.
5. **Plan for mantra being down.** If mantra reboots, the LAN loses DNS.
   Either accept that, or run a second Pi-hole and hand out both
   addresses.

## Sources

- [OPNsense Docs – Unbound DNS](https://docs.opnsense.org/manual/unbound.html)
- [OPNsense forum – Source-based policy matching in Unbound blocklists](https://forum.opnsense.org/index.php?topic=51137.0)
- [OPNsense forum – 25.7.8 Unbound blocklist source nets](https://forum.opnsense.org/index.php?topic=49876.0)
- [OPNsense forum – Excluding specific clients from Unbound blocklists](https://forum.opnsense.org/index.php?topic=50069.0)
- [Pi-hole – Introducing Pi-hole v6](https://pi-hole.net/blog/2025/02/18/introducing-pi-hole-v6/)
- [AlternativeTo – Pi-hole FTL v6.6 / Web v6.5 release](https://alternativeto.net/news/2026/4/pi-hole-releases-ftl-v6-6-web-v6-5-and-core-v6-4-1-with-security-fixes-adds-mac-control)
