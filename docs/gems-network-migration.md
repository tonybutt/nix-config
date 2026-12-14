# gems Network Migration — 192.168.86.x to 10.10.x

Moving the gems Talos cluster from the Google Wifi subnet
(`192.168.86.0/24`) to the OPNsense LAN (`10.10.1.0/24`). It also covers
turning on Cilium BGP, running external-dns against Unbound, and running
the UniFi controller in the cluster.

The cluster keeps its old addresses through the router swap, then moves
one node at a time. That keeps etcd healthy throughout and gives you a
way back at every step. The address plan and the OPNsense side are in
[protectli-opnsense-setup.md](./protectli-opnsense-setup.md).

Researched 2026-12-03 against Talos 1.14.5, Kubernetes 1.37.2 and
Cilium 1.20.4 (the versions in the gems repo).

## Addresses

| Node / service          | Old             | New            |
| ----------------------- | --------------- | -------------- |
| gem-master-0            | `192.168.86.35` | `10.10.1.21`   |
| gem-master-1            | `192.168.86.21` | `10.10.1.22`   |
| gem-master-2            | `192.168.86.31` | `10.10.1.23`   |
| gem-worker-0            | `192.168.86.25` | `10.10.1.31`   |
| gem-worker-1            | `192.168.86.33` | `10.10.1.32`   |
| Kubernetes API (shared) | `192.168.86.69` | `10.10.1.240`  |
| Cilium gateway          | `192.168.86.10` | `10.10.200.10` |
| UniFi controller        | —               | `10.10.200.11` |

`docs/storage.md` lists gem-worker-1 as `.37`, but `nix/nodes.nix` says
`.33`. Check which is right with `talosctl get addresses`.

Files in the gems repo that hold these addresses:

- `nix/nodes.nix`: the cluster endpoint and node IPs
- `talos/nodes/*.yaml`: the shared API address (`vip`) and `certSANs`
- `talos/patches/controlplane.yaml`: API server cert SANs
  (`.69`, `.250`)
- `infrastructure/configs/cilium/ippool.yaml`: the LoadBalancer pool
- `docs/immich.md`, `docs/storage.md`: docs that mention the addresses

In nix-config, `hosts/atlas` and `hosts/kiosk` hard-code
`192.168.86.10`.

## Phase 1 — Before the cutover (still on Google Wifi)

None of these steps change any addresses, so nothing breaks.

1. **Snapshot etcd.**

   ```bash
   talosctl -n 192.168.86.35 etcd snapshot \
     ~/talos-backups/etcd-$(date +%Y%m%d-%H%M%S)-pre-renumber.db
   ```

2. **Add the new addresses to the certificates.** Add `10.10.1.240` and
   all five new node IPs to the `certSANs` in `talos/nodes/*.yaml` and
   `talos/patches/controlplane.yaml`, next to the old ones, then apply
   the configs. The API certificate then stays valid on either network.
3. **Pin the current addresses.** Each node's interface uses
   `dhcp: true`. Replace that with its current address as a static
   address (`/24`), a default route via `192.168.86.1`, and nameservers.
   Google Wifi is already `192.168.86.1`, so nothing changes now. After
   the swap, the nodes keep these addresses instead of picking up new
   ones from OPNsense at random times.
4. **Note each node's MAC address** for the DHCP reservations:

   ```bash
   talosctl -n <node> get links
   ```

5. **Turn on BGP in Cilium, but don't use it yet.** Add
   `bgpControlPlane.enabled: true` to
   `infrastructure/controllers/cilium/helm-values.yaml` and roll it out.
   Leave `l2announcements` on. Nothing peers yet.

## Phase 2 — Router swap

The cluster runs on `192.168.86.x` behind OPNsense, and OPNsense
temporarily answers on both subnets.

1. **Add the old subnet to OPNsense:** under **Interfaces → Virtual IPs →
   Settings**, add an **IP Alias** `192.168.86.1/24` on LAN. Nodes find
   their gateway at the same address as before.
2. **Allow it through:**
   - **Firewall → Rules → LAN:** add a pass rule with source
     `192.168.86.0/24`, gateway `DUAL_WAN`, for the old addresses.
   - **Firewall → NAT → Outbound:** check that `192.168.86.0/24` has a
     NAT rule. If automatic mode didn't create one, switch to Hybrid and
     add it.
   - **Unbound → Access Lists:** allow `192.168.86.0/24` if lookups from
     the nodes are refused.
3. **Swap:** move the switch uplink from Google Wifi to `igb1`.
4. **Check:**
   - `kubectl get nodes`: all five are Ready.
   - `https://immich-lan.abutt.dev` loads. The L2 announcement for
     `192.168.86.10` still works, because OPNsense now answers on that
     subnet.

## Phase 3 — Move the nodes one at a time

Start with the workers, then the control-plane nodes. Finish one node
before starting the next.

### Workers

1. In OPNsense, add the DHCP reservation for the node (MAC → new IP).
2. Change the node's interface back to `dhcp: true`, or set the new
   static address with gateway `10.10.1.1`. Apply and reboot.
3. Check that the node is Ready with its new IP:
   `kubectl get nodes -o wide`.

### Control-plane nodes

etcd members find each other by IP address, and I couldn't find a
documented way to change a running member's IP in Talos. So each
control-plane node leaves etcd, gets its new address, and rejoins as a
fresh member.

1. Check that etcd is healthy with three members:

   ```bash
   talosctl -n <healthy-cp> etcd members
   talosctl -n <healthy-cp> etcd status
   ```

2. Remove the node from etcd and wipe its local state:

   ```bash
   talosctl -n <old-ip> reset --graceful --reboot \
     --system-labels-to-wipe EPHEMERAL
   ```

   `--graceful` makes it leave etcd cleanly first. The install and
   machine config stay.

3. While it reboots, add its DHCP reservation, then apply the config
   with the new address in the node file. Keep the shared API address at
   `192.168.86.69` for now.
4. Wait until `talosctl etcd members` shows three members again, with
   the new IP, and `etcd status` is healthy. Then do the next node.

If etcd loses quorum, restore from the Phase 1 snapshot by following
the Talos disaster recovery guide (`talosctl bootstrap --recover-from`).

### Move the shared API address

Once all three control-plane nodes are on `10.10.1.x`:

1. Change `vip` in each `talos/nodes/gem-master-*.yaml` to
   `10.10.1.240`, and the endpoint in `nix/nodes.nix` to
   `https://10.10.1.240:6443`. Regenerate and apply to every node,
   because workers use the endpoint too.
2. Update the endpoints in your `talosconfig` and kubeconfig.
3. Check `kubectl get nodes` through the new address.

## Phase 4 — BGP and the new LoadBalancer pool

1. **OPNsense:** set up FRR and the five neighbors (step 11 in
   [protectli-opnsense-setup.md](./protectli-opnsense-setup.md)).
2. **gems:** add the BGP resources to `infrastructure/configs/cilium/`:

   ```yaml
   apiVersion: cilium.io/v2
   kind: CiliumBGPClusterConfig
   metadata: { name: home }
   spec:
     nodeSelector: { matchLabels: {} } # every node peers
     bgpInstances:
       - name: home
         localASN: 64513
         peers:
           - name: opnsense
             peerASN: 64512
             peerAddress: 10.10.1.1
             peerConfigRef: { name: opnsense }
   ---
   apiVersion: cilium.io/v2
   kind: CiliumBGPPeerConfig
   metadata: { name: opnsense }
   spec:
     gracefulRestart: { enabled: true, restartTimeSeconds: 120 }
     families:
       - afi: ipv4
         safi: unicast
         advertisements:
           matchLabels: { advertise: bgp }
   ---
   apiVersion: cilium.io/v2
   kind: CiliumBGPAdvertisement
   metadata:
     name: lb-ips
     labels: { advertise: bgp }
   spec:
     advertisements:
       - advertisementType: Service
         service: { addresses: [LoadBalancerIP] }
         selector:
           matchExpressions:
             - { key: somekey, operator: NotIn, values: [never-used-value] }
   ```

   `gracefulRestart` stops your services from dropping off the network
   while a Cilium agent restarts.

3. **Check the peering:** `cilium bgp peers` shows five sessions, and
   OPNsense shows all five neighbors _Established_.
4. **Switch the pool:** change `ippool.yaml` to `10.10.200.0/24`. Pin
   the gateway to `10.10.200.10` with the
   `lbipam.cilium.io/ips` annotation. Check that OPNsense learns the
   `/32`, then that `https://immich-lan.abutt.dev` loads.
5. **Remove L2 announcements:** set `l2announcements.enabled: false` and
   delete `l2announcementpolicy.yaml`.
6. **Update the references:**
   - nix-config: drop the `192.168.86.10` hosts entries in atlas and
     kiosk. Unbound answers for those names (see external-dns below).
   - Cloudflare: change the `immich-lan.abutt.dev` record to
     `10.10.200.10`, or remove it once Unbound answers locally.
   - gems docs: update `docs/immich.md` and `docs/storage.md`.

## Phase 5 — Clean up

1. Remove the `192.168.86.1/24` virtual IP, plus the firewall, NAT and
   Unbound entries you added for it.
2. Remove the old addresses from `certSANs` (`192.168.86.69`,
   `192.168.86.250` and the old node IPs).
3. Take a fresh etcd snapshot.

## external-dns for Unbound

external-dns can create Unbound records for gems services
automatically, the same way it would for Pi-hole.

- **Unbound:** use
  [crutonjohn/external-dns-opnsense-webhook](https://github.com/crutonjohn/external-dns-opnsense-webhook),
  a webhook provider that external-dns runs as a sidecar. It writes A,
  AAAA and TXT records as Unbound host overrides, and CNAMEs as aliases.
  TXT records, which external-dns uses to track which records it owns,
  need OPNsense 25.7 or later. The latest release is v1.0.0 (Dec 2025)
  and the repo is still active, but its README calls it experimental.
  The other Unbound webhooks are archived (jobs62) or haven't changed
  since 2024 (boundation).
- **Pi-hole:** external-dns has a built-in `pihole` provider. In the
  current release (v0.24.0) it uses Pi-hole v6's API.

Setup for the Unbound webhook:

1. **OPNsense user:** create an API user in a group limited to
   _Services: Unbound DNS: Edit Host and Domain Override_,
   _Services: Unbound (MVC)_ and _Status: DNS Overview_. Store its API key
   and secret as a SOPS secret in gems.
2. **Deploy:** install the external-dns Helm chart with
   `provider.name: webhook`, the webhook image pinned to a release tag,
   and `OPNSENSE_HOST=https://10.10.1.1`.
3. **Domain filter:** set `--domain-filter=abutt.dev` and the
   `gateway-httproute` source. external-dns then creates a record for
   each HTTPRoute hostname, pointing at the gateway's LoadBalancer IP.

Two things to watch:

- **It owns everything in its domain.** The webhook can delete any
  manual host override under the domain it manages. Remove the manual
  `task.abutt.dev` and `immich-lan.abutt.dev` overrides once it's
  running, and keep manual entries on `.lan`.
- **opnsctl may fight it.** `opnsctl.toml` also manages Unbound host
  overrides. Keep opnsctl to `.lan` names. If `opnsctl apply` deletes
  overrides it doesn't know about, it will remove external-dns's records
  on every apply.

This only affects local DNS. The public `*.abutt.dev` records still
point at the Cloudflare tunnel.

## UniFi controller in gems

- **Image:** build with nix2container from `pkgs.unifi` (10.6.111,
  unfree) plus a MongoDB. `mongodb-ce` (8.3.17) is a prebuilt binary.
  `mongodb-7_0`, the NixOS module's default, has to compile from source
  for hours. Check that UniFi 10.6 supports MongoDB 8.3 before choosing
  it.
- **Storage:** a persistent volume (OpenEBS ZFS) for the data directory.
  Turn on the controller's automatic backups.
- **Service:** one LoadBalancer Service at `10.10.200.11` with
  `8080/tcp` (inform), `8443/tcp` (UI), `3478/udp` (STUN) and
  `10001/udp` (discovery).
- **Adoption:** set **Inform Host override** to `10.10.200.11` in the
  controller's settings. The `unifi.lan` override in Unbound points new
  devices there.
- **Old controller:** it's gone, so the USW Pro needs a factory reset
  before it can be adopted. See step 10 in
  [protectli-opnsense-setup.md](./protectli-opnsense-setup.md).

## Sources

- [Cilium – BGP Control Plane](https://docs.cilium.io/en/stable/network/bgp-control-plane/bgp-control-plane/)
- [Talos – Disaster recovery](https://www.talos.dev/latest/advanced/disaster-recovery/)
- [Broadcom KB – Control plane node IPs have changed (etcd caveat)](https://knowledge.broadcom.com/external/article/414949/control-plane-nodes-ips-have-changed.html)
- [crutonjohn/external-dns-opnsense-webhook](https://github.com/crutonjohn/external-dns-opnsense-webhook)
- [external-dns – Webhook provider](https://kubernetes-sigs.github.io/external-dns/latest/docs/tutorials/webhook-provider/)
- [external-dns – Pi-hole provider source](https://github.com/kubernetes-sigs/external-dns/tree/master/provider/pihole)
