<div align="center">

# Palveni Connect

**Reach the services in your home from your own apps: direct when the network allows it, relayed when it must be, with accounts, sharing and relays you run yourself.**

English | [简体中文](README.zh-CN.md)

</div>

<p align="center">
  <img src="assets/screenshots/console-overview.svg" alt="Terminal console: overview" width="49%">
  <img src="assets/screenshots/web-overview.png" alt="Web console: overview" width="49%">
</p>

Palveni Connect is a small, self-hostable connection service with one job: letting apps such as [Primuse](https://github.com/chenqi92/primuse) open the Navidrome, Jellyfin, SMB or WebDAV server at home from anywhere, without opening ports on the router, and without the server operator ever seeing the content.

- **Peer to peer first.** Apps and home nodes talk directly over QUIC ([iroh](https://github.com/n0-computer/iroh)) whenever the network allows it; relays only help to set the connection up.
- **Relaying costs bandwidth, so it is off by default.** A rate-limited *signal relay* is always there for setting up connections. The *data relay*, fast enough for media, stays off until the operator switches it on and grants an allowance to a registration channel or an account; it limits each connection (50 Mbit/s by default), so one person cannot take a relay's whole uplink.
- **Invite-only sign-up.** Registration is closed by default. Administrators create registration channels and hand out their invite codes; each channel has its own account limit and data-relay policy, which can be overridden per account.
- **Accounts and per-service sharing.** Nodes join an account with a code shown on the node (its short form only on the node's own network) or a one-time key; sharing is per service with an optional expiry; one account can never see or reach another account's nodes.
- **Edges in several regions.** Extra relays join with a one-time token; every endpoint measures its latency to all of them and homes on the nearest.
- **Accounts from your own site.** People who already have an account on the operator's website sign in with it; the website finds, lists, prepares, changes and removes their accounts (above all their data-relay access) through an internal API that only answers on the private network. See [Accounts from another site](#accounts-from-another-site).
- **The server never holds your content, nor where your home is.** Tunnels are end-to-end encrypted, and the control server keeps no network addresses of home nodes. The *node lock*, which apps can set on every new node, makes a node accept only devices certified by keys its owner holds, so the control server alone cannot open it. See [What the server can see](#what-the-server-can-see).
- **No web front end by default.** Administration happens in a terminal console on the server itself, with live figures for every relay. A web console exists, but it is off unless the configuration allows it, and even then it opens only for an hour or four at a time from the terminal console.
- **Home nodes you can see into.** Packages for Synology DSM and fnOS, a Compose template for UGREEN and other NAS, static Linux and universal macOS programs. Each node has a terminal console, `paln`, and an optional web page that answers only on its own machine and the home network; services take any name, in any language, and changes apply without a restart. See [Home node](#home-node).

## Contents

- [Screenshots](#screenshots)
- [How it works](#how-it-works)
- [Architecture](#architecture)
- [Related projects](#related-projects)
- [Using it from another project](#using-it-from-another-project)
- [Deploying](#deploying)
- [Home node](#home-node)
- [Administration](#administration)
- [Accounts from another site](#accounts-from-another-site)
- [What the server can see](#what-the-server-can-see)
- [Isolation](#isolation)
- [Security model](#security-model)
- [Install with an AI assistant](#install-with-an-ai-assistant)
- [Development](#development)

## Screenshots

| Terminal console (`palveni-connect console`) | Web console (off by default) |
|---|---|
| ![Accounts](assets/screenshots/console-accounts.svg) | ![Accounts](assets/screenshots/web-accounts.png) |
| ![Registration channels](assets/screenshots/console-channels.svg) | ![Registration channels](assets/screenshots/web-channels.png) |
| ![Edge relays](assets/screenshots/console-edges.svg) | ![Edge relays](assets/screenshots/web-edges.png) |
| ![Inviting an edge](assets/screenshots/console-invite.svg) | ![Sign-in](assets/screenshots/web-login.png) |
| ![Settings: the web console opened for an hour](assets/screenshots/console-settings.svg) | ![Settings](assets/screenshots/web-settings.png) |

The terminal console follows your locale (English, or Chinese when `LANG` starts with `zh`).

## How it works

```mermaid
sequenceDiagram
    autonumber
    participant App as App on a phone
    participant Control as Control server
    participant Relay as Signal relay
    participant Node as Home node (NAS)
    Node->>Control: sync: my home relay, my services
    Node->>Relay: stay connected (home relay)
    App->>Control: grant for node N, services S
    Control-->>App: signed grant (10 min) + node key and home relay
    App->>Relay: QUIC handshake to node N (via relay)
    Relay->>Node: forwards ciphertext
    App-->>Node: inside the encrypted connection: our addresses
    App-->>Node: both sides send to each other's addresses
    Note over App,Node: QUIC moves to the direct path, the relay drops out
    App->>Node: hello + grant, then one stream per TCP connection
    Node->>Node: verify grant offline, forward to 127.0.0.1:4533
```

1. Every app install and every home node owns an Ed25519 key; the public key is its address.
2. A home node stays connected to its home relay and tells the control server which relay that is. It never reports its network addresses: the control server does not store or hand out where a home is.
3. To reach a node, the app asks the control server for a **grant**: a token signed by the server, valid for 10 minutes, naming the node, the app's own key, the services and whether relayed data is allowed.
4. The app dials the node through the relay. Inside that end-to-end encrypted connection the two ends tell each other their addresses, then send packets to each other; each NAT sees outgoing traffic first and lets the replies in. QUIC switches to the direct path as soon as it works.
5. The node checks the grant offline against the server key it pinned at enrollment, checks that it names the key the QUIC handshake just authenticated, and forwards each stream to the service it names, and only to the services listed in its configuration.
6. If no direct path can be found (for example both sides behind strict NAT), the tunnel stays on a relay. Over the signal relay the node refuses to carry data; over the data relay (when the owner has an allowance) it runs at media speed, up to the relay's per-connection limit (50 Mbit/s by default).
7. Nothing stays busy while the app does not use a node: a tunnel with no connection for three minutes is closed, and a minute after the last tunnel the device's endpoint goes too (no relay connection, no keep-alives). The next connection opens both again in about a second, on the same loopback port.

## Architecture

```mermaid
flowchart LR
    subgraph Cloud["Your servers"]
        C["Control server<br/>accounts, devices, shares,<br/>grants, relay directory"]
        S["Signal relay<br/>rate limited"]
        D["Data relay<br/>media speed, off by default"]
        E["Edge relays<br/>other regions"]
        C --- S
        C --- D
        E -. "join token, heartbeat,<br/>admission questions" .-> C
    end
    subgraph Home["Home network"]
        N["Home node<br/>palveni-node"]
        M["Navidrome / Jellyfin /<br/>SMB / WebDAV"]
        N --> M
    end
    A["Apps<br/>Primuse, Viozi, Lineby"]
    A -- "HTTPS: sign in, grants" --> C
    N -- "HTTPS: sync, revocations" --> C
    A <== "QUIC tunnel, end-to-end encrypted<br/>direct, or through a relay" ==> N
```

| Component | Binary / crate | Runs on | Role |
|---|---|---|---|
| Control server | `palveni-connect serve` | your server | accounts, devices, nodes, shares, grant signing, relay directory; can run the signal and data relays itself |
| Edge relay | `palveni-connect relay` | servers in other regions | relays only; asks the control server whom to admit |
| Home node | `palveni-node run` | NAS, home server, Mac, container | verifies grants, forwards streams to the local services it offers; managed with `paln` and an optional web page |
| Client library | `palveni-connect-client` | inside apps | sign-in, device registration, tunnels, loopback forwards, grant renewal, path status |
| Protocol | `palveni-connect-proto` | everywhere | identities, grants, device certificates, wire frames, API types |
| Consoles | `palveni-connect console`, `/admin` | the control server | terminal console (always available locally), web console (off by default) |

**Relay tiers.** The signal relay admits every registered endpoint and limits each connection to 8 KiB/s by default: enough to set up connections, far too little for media. The data relay limits each connection as well, to 50 Mbit/s by default (`bytes_per_second` and `burst_bytes` under `[relay.data]`, on the control server and on edges alike; `"unlimited"` turns the limit off), so a few heavy users cannot crowd out everyone else. It admits only accounts with an allowance, their own or their registration channel's (and people a node with an allowance was shared with, using the node owner's allowance), and only while the operator has switched it on. A grant carries a `relay` flag; without it the node serves streams only over a direct path. Nodes of entitled owners live on the data relay and are kept off the signal relay.

**Edges and route selection.** An edge joins once with a one-time token (`palveni-connect edge invite`), then reports every 10 seconds; only enabled edges that reported recently are listed. Endpoints measure their latency to every listed relay and home on the nearest, with hysteresis, so a node and a phone in different places each pick their own closest relay, without DNS-based routing. Apps can be given several addresses of the same control server (for example on different networks); the client asks all of them and keeps the first that answers with the expected server key.

**Accounts and isolation.** Nodes join an account by code (the node shows `KX7M-4QPD-9WTH-C3NB`, the owner types it into a signed-in app, so the node never sees a password) or with a one-time key for headless installs. On the node's own network the first 8 symbols are enough; from anywhere else the app needs all 16, so guessing a short code does not take someone's node from afar (see [Joining by code](#joining-by-code)). Registering a device or a node requires a signature over a single-use challenge. Shares name services and may expire; withdrawing a share, removing a device, or disabling or deleting an account produces revocations that nodes pick up within one sync (15 seconds) and that close live tunnels. Objects you cannot access and objects that do not exist both answer 404. Bearer tokens have distinct prefixes, live in separate tables and are stored only as hashes.

## Related projects

| Project | What it is | How it uses Palveni Connect |
|---|---|---|
| [Primuse](https://github.com/chenqi92/primuse) | Music player for iOS, macOS and Apple TV with NAS, media-server, cloud-drive and WebDAV sources | a remote-access option per source: reach a home Navidrome, Jellyfin, SMB or WebDAV server through a node |
| Viozi | Video player (in development) | the same remote-access option for home video libraries; benefits most from direct paths and data-relay allowances |
| Lineby | Reading app (in development) | the same client library for reaching a home library server |
| Palveni Server | Self-hosted media server | shares the Ed25519 key file format (`palveni-ed25519-secret-v1:`); do not reuse one key file for both |
| [iroh](https://github.com/n0-computer/iroh) | QUIC transport with direct connections, relays and multipath | the transport underneath; Palveni Connect adds accounts, grants, sharing, relay tiers and edges |

## Using it from another project

The source address of a media server does not change. Palveni Connect becomes one more way to reach it, next to "direct" and vendor tunnels such as Synology QuickConnect.

1. **Configuration.** In the source editor, add a remote-access option "Palveni Connect" and store only the node id and the service id (for example node "Home NAS", service `navidrome`). The node keeps the real target address.
2. **At run time.** Open a tunnel and forward the service to a loopback port, then point the existing client code at `http://127.0.0.1:<port>`. Nothing else in the networking code changes.
3. **Route choice.** Keep preferring the LAN address at home; use the tunnel when away. `Tunnel::path()` says whether traffic is direct or relayed, so the app can lower the bitrate on a relay.
4. **Identity.** Generate one key per app install, keep it in the keychain, and register it once per account (`ControlApi::register_device`).

```toml
# Cargo.toml
[dependencies]
palveni-connect-client = { git = "https://github.com/chenqi92/palveni-connect", default-features = false }
palveni-connect-proto = { git = "https://github.com/chenqi92/palveni-connect" }
```

```rust
use palveni_connect_client::{Connector, ConnectorOptions, ControlApi};
use palveni_connect_proto::{SecretIdentity, ServiceScope};

async fn open_navidrome(identity: &SecretIdentity) -> anyhow::Result<()> {
    // Several addresses of the same server; the fastest that answers wins.
    let urls = ["https://connect.example.com".to_owned()];
    let (api, info) = ControlApi::fastest(&urls, None).await?;
    api.login("alice", "correct horse battery").await?;
    let device = api.register_device(identity, "Alice's iPhone", Some("ios")).await?;

    let connector =
        Connector::bind(identity, api.clone(), &device.id, &info.relays, ConnectorOptions::default())
            .await?;
    let node = api.nodes().await?.into_iter().next().expect("a node");
    let tunnel = connector
        .open(&node.id, Some(ServiceScope::only(["navidrome"])))
        .await?;
    let forward = tunnel.forward("navidrome", "127.0.0.1:0".parse()?).await?;
    println!("Navidrome is at http://{}", forward.local_addr());
    println!("path: {:?}", tunnel.path().kind); // Direct or Relay
    Ok(())
}
```

**Apple platforms.** [`apple/PalveniConnect`](apple/PalveniConnect) is a Swift package (iOS 16, macOS 13, tvOS 16) over the same Rust client, with bindings generated by UniFFI; `scripts/build-xcframework.sh` builds its XCFramework on a Mac. `ConnectClient` covers sign-in, devices, nodes and shares; `ConnectClient.serve` returns a `ServiceEndpoint`, a loopback port per node and service that stays the same for the life of the process, with `warmUp()`, `path()` and `stop()`. `DeviceKeychain` keeps the device key, the session and the device id in the device-only keychain; `signIn(…)` and `signUp(…, inviteCode:…)` sign in or create the account, register the install and save both; `deleteAccount(keychain:)` deletes the account on the server and forgets both, as `signOut(keychain:)` does (see [Deleting an account](#accounts-channels-and-invite-codes)). `serverInfo().invites` tells an app whether to show an invite-code field. For an HTTPS service, connect to the loopback port and validate the certificate against the service's own host name.

Apps add it as a remote package pinned to a release; SwiftPM downloads the XCFramework attached to that release:

```swift
.package(url: "https://github.com/chenqi92/palveni-connect", exact: "0.2.1")
```

The tvOS Simulator slice is arm64 only: Rust ships no prebuilt standard library for x86_64 tvOS simulators. A tvOS app target (and a test target hosted by it) sets `EXCLUDED_ARCHS[sdk=appletvsimulator*] = x86_64`, or generic tvOS Simulator builds fail to link. Devices and the iOS Simulator are not affected.

**Locked nodes.** A locked node admits a device only with a certificate from one of its owner's lock keys, so apps should lock every node by default:

1. Make the owner's lock key once (`lock::generate_lock_key`; on Apple platforms `DeviceKeychain.lockKeyCreatingIfNeeded()`, which keeps it in the iCloud Keychain so all of the owner's devices have it). It never goes to the control server.
2. Certify each of the owner's devices with it (`lock::certify_device`, `signDeviceCertificate`, or `ConnectClient.certifyThisDevice(with:label:)`) and present the certificates with `set_certificates`. To share a locked node, also certify the other person's device key.
3. Lock new nodes from birth: when the app creates an enrollment key, it shows a setup command with both `PALVENI_NODE_ENROLL_KEY` and `PALVENI_NODE_LOCK_KEYS=<the lock's public key>`. A node that enrolled with the code it showed instead accepts one lock from its owner's device over the tunnel within 30 minutes: `Connector::lock_node` / `ConnectClient.lockNode`.
4. `node_lock` reads a node's lock (whether it is locked, key fingerprints) through the tunnel; `change_node_lock` rotates, adds or removes keys with a request signed by a current lock key.

From the command line: `palveni-connect-cli lock keygen`, `lock sign --key lock.key --device <device key>`, `lock add <certificate>`, `lock status <node>`, `lock set <node> --lock-key <key>` and `lock change <node> --key lock.key --lock-key <key>`.

## Deploying

Each release publishes images for `linux/amd64` and `linux/arm64` (see [Releasing](#releasing)):

| Image | GHCR | Docker Hub |
|---|---|---|
| control server and edge relay | `ghcr.io/chenqi92/palveni-connect` | `palveni/palveni-connect` |
| home node | `ghcr.io/chenqi92/palveni-node` | `palveni/palveni-node` |

To build one yourself: `docker build --target connect -t palveni-connect .` (or `--target node`).

Examples live in [`deploy/`](deploy): `compose.yaml`, `connect.toml`, `edge.toml`, `node.toml`.

```sh
# Control server (relays need a real TLS certificate in deploy/certs)
docker compose -f deploy/compose.yaml up -d connect
docker compose -f deploy/compose.yaml exec connect palveni-connect user add --admin admin
docker compose -f deploy/compose.yaml exec connect palveni-connect console

# Edge relay in another region (token from `palveni-connect edge invite east-1 --region east`)
PALVENI_EDGE_JOIN_TOKEN=pcj_... docker compose -f deploy/compose.yaml --profile edge up -d edge

# Home node on a NAS (key created in an app, or with `palveni-connect-cli enroll-key`),
# locked from its first start with the owner's lock key (the app shows both)
PALVENI_NODE_ENROLL_KEY=pck_... PALVENI_NODE_LOCK_KEYS=<lock public key> \
  docker compose -f deploy/compose.yaml --profile node up -d node
```

| Port | Protocol | Purpose |
|---|---|---|
| 7270 | TCP | API; bind it to loopback and put a TLS reverse proxy in front |
| 3340 / 3341 | TCP | signal relay (HTTP / HTTPS) |
| 7842 | UDP | QUIC address discovery (keep this port number) |
| 3350 / 3351 | TCP | data relay (unused until switched on) |
| 7271 | TCP | internal API for the operator's own systems: only with `[internal]`, only on the private network (see [Accounts from another site](#accounts-from-another-site)) |

The home node needs `network_mode: host`: direct connections use the host's UDP sockets and the services it forwards to are usually on the LAN.

Clients check for captive portals with `http://<relay host>/generate_204` on port 80. If a reverse proxy already owns port 80 on a relay's host, forward that one path to the relay's HTTP port (3340); otherwise the check reports a captive portal that is not there.

The relay ports can be changed in the configuration (the relay URL carries the HTTPS port), except 7842/UDP, which clients assume.

### Several entries

One control server can have more than one address: when some networks cannot reach the main one, put a reverse proxy elsewhere that forwards to it. Behind every entry is the same server with the same signing key, and nodes and apps check that key, so the entry used does not matter.

- **Apps**: pass the other entries with `ConnectClient.withAlternates` (in Swift, `ConnectClient.restore(controlURL:alternateURLs:keychain:)`). When the main address cannot be reached the client moves to the next one and uses the one that answered first from then on. It moves only when no connection was made, so nothing is sent twice; the session goes along, so list only entries of the same server.
- **Home nodes**: `control_url` may be any entry; `server_key` stays the same.
- **Proxies in a chain**: each hop passes `X-Forwarded-For` along, and the outermost one overwrites it with the real client address (never keeping what the client sent). List those proxies in `trusted_proxies` under `[api]` on the control server, so sign-in and other limits count the real client, and short node codes are checked against the client's network.

### Joining by code

`palveni-node enroll` without a key shows a code of 16 symbols, valid for 10 minutes, and waits:

```text
  On the same network as this node, the first 8 symbols are enough:
      KX7M-4QPD
  Anywhere else, enter the full code:
      KX7M-4QPD-9WTH-C3NB
```

- **On the node's network** the first 8 symbols are enough: the phone reaches the control server from the same public IPv4 address as the node, or from the same IPv6 /64.
- **From anywhere else** the app needs all 16. The full code appears only in the node's own output; whoever types it first gets the node, so keep it to yourself.
- **For a node you are not near**, an enrollment key (`pck_…`, created in an app or with `palveni-connect-cli enroll-key`) is still the better way: nobody needs to read a code off the node, and the setup command can lock the node from its first start.

Case, spaces and dashes do not matter. A short code typed on another network is refused with 403 `different_network` (`ClientError::DifferentNetwork`; in Swift `ConnectError.DifferentNetwork`), a wrong or expired code with 404. A code that already added its node returns that node again to the same account (a retried request) and answers any other account with 409 `code_used` (`ClientError::CodeUsed`, `ConnectError.CodeUsed`): someone else got there first. The node prints the account it joined; if that is not yours, delete `node.key` and `node.json` from its data directory and enroll it again. Every attempt, short or full, counts against the same limits: per account, per address and across all accounts.

Devices on one home network can still look like different networks to the control server: one reaching it over IPv4 and the other over IPv6, a phone on mobile data, a control server on the home network itself (it sees each device's private address), or a control server restarted since the code was shown. The full code works in all of these. Behind a reverse proxy, set `client_ip_header` under `[api]`: otherwise every client seems to come from the proxy, and short codes would work from anywhere.

Older nodes print the 16 symbols as they receive them; typed in full, they work from anywhere. Older clients send what is typed and see `different_network` as a plain 403 refusal (`Forbidden`) and `code_used` as a 409 server error, both with the server's message.

## Home node

The home node, `palveni-node`, runs next to the services it offers: on a NAS, a home server, a Mac or in a container. It only forwards tunnels to the services you list, and the services' own sign-in still applies.

<p align="center">
  <img src="assets/screenshots/paln-overview.svg" alt="paln: overview" width="49%">
  <img src="assets/screenshots/node-web-overview.png" alt="The node's web page: overview" width="49%">
</p>

| Where | Install | Managed with |
|---|---|---|
| Synology DSM 7 | `PalveniNode-<arch>-<version>.spk` from the release, Package Center › Manual Install | main menu › Palveni Node (home network, password from the install wizard), `sudo paln` over SSH |
| fnOS | `palveninode_<version>_<x86\|arm>.fpk`, App Center › Manual install | desktop icon (fnOS sign-in, administrators only), `sudo paln` over SSH |
| UGREEN and other NAS with Docker | [`deploy/node-compose.yaml`](deploy/node-compose.yaml) | `http://<NAS>:7272` (setup code in the container log), `docker exec -it palveni-node paln` |
| Linux | `palveni-node-<version>-linux-<arch>.tar.gz` (static, any distribution) | `sudo paln`; the web page when opened |
| macOS 13+ | `palveni-node-<version>-macos-universal.tar.gz` | `paln`, `http://127.0.0.1:7272` |
| Android 8.0+ (spare phone / TV box) | `palveni-node-<version>-android.apk` | Built-in app UI (overview, services, account, logs, local node lock & keep-alive center) |
| Docker on a server | `palveni/palveni-node`, [`deploy/compose.yaml`](deploy/compose.yaml) | `docker compose exec node paln`, or [`deploy/paln`](deploy/paln) on the host |

A node that has not joined an account waits for it (it used to exit): `paln` and the web page show the code to enter in the app, or take a one-time key (`pck_…`). With `PALVENI_NODE_ENROLL_KEY` it joins at its first start, as before.

### Synology DSM 7

1. Download the `.spk` for your NAS: `x86_64` for Intel and AMD models, `armv8` for 64-bit ARM ones (for example the RTD1296, RTD1619 and Armada 37xx families).
2. **Package Center › Manual Install**, choose the file. The package is not signed by Synology, so DSM warns about an unknown publisher; continue.
3. The wizard asks for the node's name, the control server (keep the default for `connect.palveni.com`), an optional enrollment key and lock keys, and a password for the management page.
4. Open **Palveni Node** from the main menu (administrators only). It opens `http://<NAS>:7272` on the home network. Join the account on the Account page if you gave no key, then add services.

The package runs as its own user (`run-as: package`), never as root. Its data stays in `/var/packages/PalveniNode/var` across upgrades; uninstalling asks whether to keep it. DSM's firewall lists "Palveni Node" for port 7272; the port is not offered for router port forwarding.

### fnOS

1. Download the `.fpk`: `x86` or `arm`.
2. **App Center › Manual install** (bottom left), choose the file. It is not signed yet, so fnOS warns about an unverified app; continue.
3. The wizard asks for the name, the control server and an optional key and lock keys.
4. Open **Palveni Node** from the desktop. It goes through fnOS's own gateway: fnOS checks your sign-in, and the node lets administrators in. No port of its own is opened.

### UGREEN, and any NAS with Docker

In UGOS Pro: **Docker › Project › Create**, paste [`deploy/node-compose.yaml`](deploy/node-compose.yaml) (change the image version to the latest release), and deploy. The container log shows the web page's one-time setup code; open `http://<NAS>:7272`, set a password, join the account and add services. In a terminal: `docker exec -it palveni-node paln`. The same file works in Synology's Container Manager and on other NAS.

### Linux

```sh
tar xzf palveni-node-<version>-linux-x86_64.tar.gz && cd palveni-node-<version>-linux-x86_64
sudo useradd --system --home /var/lib/palveni-node --shell /usr/sbin/nologin palveni-node
sudo install -m 755 palveni-node /usr/local/bin/ && sudo ln -sf palveni-node /usr/local/bin/paln
sudo install -d /etc/palveni-node && sudo install -m 644 node.toml /etc/palveni-node/   # edit it first
sudo install -m 644 palveni-node.service /etc/systemd/system/
sudo systemctl enable --now palveni-node
sudo paln
```

The binary is static (musl): no glibc version to match. The systemd unit runs the node as its own user with a read-only system, no capabilities and a private data directory.

### macOS

```sh
tar xzf palveni-node-<version>-macos-universal.tar.gz && cd palveni-node-<version>-macos-universal
xattr -d com.apple.quarantine palveni-node      # not notarized yet: clear the download quarantine
sudo install -m 755 palveni-node /usr/local/bin/ && sudo ln -sf palveni-node /usr/local/bin/paln
sudo palveni-node autostart enable              # starts at boot, as you
paln
```

`autostart enable` installs a launchd daemon (`/Library/LaunchDaemons/com.palveni.node.plist`) that runs the node as you, before anyone signs in. It writes `~/Library/Application Support/Palveni Node/node.toml` if there is none, with the web page on this Mac only (`http://127.0.0.1:7272`), and prints a setup code for it. A daemon rather than a launch agent: macOS lets launchd daemons reach the home network without asking, while an agent would need the Local Network permission. `--dry-run` shows what it would install; `autostart disable` removes it. Instead of `xattr`, you can try to run it once and allow it in System Settings › Privacy & Security.

### Android

If you do not have an always-on server or NAS, a plugged-in Android phone or TV box on your home Wi-Fi can act as a home node:

1. Download and install `palveni-node-<version>-android.apk` from the release (`arm64-v8a` and `armeabi-v7a`).
2. In **Settings**, keep the default `connect.palveni.com` or switch to **Self-hosted** to enter your own control URL and optional signing key (or fetch it from `/v1/info`).
3. Start the node from **Overview**, join in **Account** (device code or one-time `pck_…` key), and add or probe services on your device or LAN host in **Services**.
4. Open **Settings › Background Keep-Alive** to allow persistent notifications, disable battery optimizations (Doze whitelist), open vendor auto-start settings, lock the app in Recents, and keep the CPU wake lock, low-latency Wi-Fi lock and watchdog enabled. Dedicated spare devices can optionally enable **VPN keep-alive mode (zero traffic)** (off by default; conflicts with other VPN apps; if enabling Always-on VPN in system settings, do not enable Block connections without VPN) or **Dim Standby** mode on the Overview screen.

### `paln`

`paln` is the node's terminal console, in the style of the control server's: status (account, online, round trip to each relay, tunnels, node lock), joining an account (the code in large type, or a key), services (add, rename, retarget, remove, and finding common services on this machine), the log, and the web page (open it for an hour or four, a setup code, forgetting the password). It follows `LANG` (Chinese when it starts with `zh`; `--lang en|zh`; `L` switches).

It talks to the running node over a socket in its data directory (`run/node.sock`), which only the node's user and root may open. When the node is not running it works on the node's files instead.

| | `paln` is |
|---|---|
| installed directly | a link to `palveni-node`, the same as `palveni-node console` |
| in the Docker image | `docker exec -it <container> paln` |
| on a Docker host | [`deploy/paln`](deploy/paln): finds the node's container and opens the console in it |
| Synology, fnOS | `sudo paln` (the node's files belong to the package's user) |

<p align="center">
  <img src="assets/screenshots/paln-join.svg" alt="paln: joining with the code" width="49%">
  <img src="assets/screenshots/paln-services.svg" alt="paln: services" width="49%">
</p>

### Services

```sh
palveni-node service add 家里的音乐 --target 127.0.0.1:4533        # any name, in any language
palveni-node service add "Photos" --target 192.168.1.10:445 --kind smb
palveni-node service rename subsonic "Living room music"          # by id or by name
palveni-node service set photos --target 192.168.1.11:445
palveni-node service remove photos
palveni-node service list
palveni-node service probe                                        # common services on this machine
```

- Services added this way, in `paln` or on the web page are kept in `services.json` in the data directory. Those written in `node.toml` stay as they are: commands do not change node.toml (in Docker it is mounted read-only), and they win over an added service with the same id or name.
- A running node applies a change at once (or within a few seconds when a file is edited) and tells the control server; the owner's apps and the people the node is shared with see the new name when they next list nodes. Streams to a removed or retargeted service end.
- The id is made from the name's letters and digits, or from the kind (`subsonic`, `smb-2`) for a name in Chinese. Shares and app settings name the id, so renaming keeps them working; the id of a removed service is not handed to a new one on its own, so a share that named it never quietly covers something else.
- Finding services looks at this machine only (loopback and its own addresses) on a short list of ports (Navidrome, Subsonic, Jellyfin, Emby, Plex, SMB, WebDAV, Audiobookshelf, Komga, calibre-web), and only when asked. Nothing else on the network is scanned.

### The web page

| | Default |
|---|---|
| `palveni-node` on the command line, Docker | off; `palveni-node web open 1h` (or `4h`) opens it for a while, `[web] enabled = true` in node.toml for good |
| Synology package | on, home network, port 7272, password from the wizard |
| fnOS package | through fnOS's gateway only (fnOS sign-in, administrators only) |
| UGREEN compose template | on, home network, port 7272, setup code in the container log |
| macOS `autostart enable` | on, this Mac only (`127.0.0.1:7272`) |

```toml
[web]
enabled = true
listen = ["lan"]           # every address, connections from outside the home network dropped;
                           # or addresses such as "127.0.0.1:7272" (loopback or home network only)
hosts = ["nas.home.arpa"]  # names it is opened by, besides IP addresses, localhost and *.local
```

- **Only this machine and the home network.** It listens on loopback or home-network addresses only (a public address in `listen` is an error), and a connection from any other source address, for example a public IPv6 address, is dropped before anything is read. Tunnels and relays never reach it: tunnels go only to the services listed, and a service pointing at the page's own port on this machine is refused.
- **First visit**: a one-time setup code (10 symbols, valid 24 hours: `paln` › Web page, `palveni-node web setup-code`, or the container log at start), then a password of at least 10 characters (Argon2id). Then sign-in, a session token in the tab (or a week with "keep me signed in"), no cookies. Five attempts per address and twenty in all per 15 minutes. Requests that change something must come from the page itself, and the `Host` must be an IP address, `localhost`, a `.local` name or one listed in `hosts` (no DNS rebinding).
- **What it cannot do**: change the node lock, leave the account, or open or close itself. Those stay with this machine (`paln`, `palveni-node lock|web`).
- **Through a NAS gateway** (fnOS): no TCP port; the system checks its own sign-in and the node admits administrators only.

<p align="center">
  <img src="assets/screenshots/node-web-services.png" alt="Web page: services" width="49%">
  <img src="assets/screenshots/node-web-join.png" alt="Web page: joining with the code" width="49%">
</p>

## Administration

### Terminal console

The console runs on the control server, reads the database directly and opens no port. It is the place for day-to-day administration:

```sh
palc                                             # short for `palveni-connect console`
palveni-connect console --lang zh                # language follows LANG; --lang en or --lang zh
docker exec -it <container> palc                 # inside the container image
```

When the server runs in Docker, install [`deploy/palc`](deploy/palc) on the host once (`sudo install -m 755 deploy/palc /usr/local/bin/palc`); `palc` then finds the control server's container and opens the console in it, in Chinese when the host's `LANG` is Chinese.

Pages: overview, accounts, registration channels, nodes, edge relays, settings, audit log. `Tab`/`←`/`→` or `1`–`7` switch pages, `↑`/`↓` select, `L` switches the language, `q` quits; the bottom line of each page lists its own actions (creating channels and invite codes, relay modes, inviting edges, settings).

**Live figures.** The overview counts home nodes online (synced within 90 seconds) and app devices active (issued a grant within 15 minutes), and lists every relay: this server's signal and data relays and each edge, with the clients connected to each right now, its version, the age of its last heartbeat, its uptime, and for edges the round trip of their heartbeat to this server. The edge relays page shows the same per edge, with its addresses. The running server records its own figures every 10 seconds; edges send theirs with every heartbeat. They are totals per relay: nothing is collected per account or per client, and no latencies of apps.

**Web console window.** Where the configuration allows the web console, the settings page opens it for 1 or 4 hours or closes it (`enter` on its row). While closed, `/admin` and the administration API answer 404, exactly as if they were switched off; at the end of the time it closes by itself. Every opening, closing and expiry goes to the audit log. If the configuration does not allow it, the page says what to set in `connect.toml`.

### Commands

```sh
palveni-connect console                          # terminal console, on the server
palveni-connect user add --admin admin           # password from a prompt or PALVENI_CONNECT_PASSWORD
palveni-connect settings set --data-relay true   # the operator switch, off by default
palveni-connect settings set --web-console 1h    # open the web console for 1h or 4h, or off
palveni-connect user set alice --data-relay on   # on, off, or inherit (the channel decides)
palveni-connect channel add early-access --max-accounts 50
palveni-connect channel invite early-access --uses 10 --days 30
palveni-connect edge invite east-1 --region east # one-time join token for an edge
palveni-connect edge list
palveni-connect internal-token create palveni-site   # service token for the internal API, printed once
palveni-connect internal-token list              # ids, labels, last use, state; never the tokens
palveni-connect internal-token revoke palveni-site   # by label or id; stops working at once
palveni-connect key                              # the grant signing key nodes pin
```

The commands open the database directly and work while the server runs; a running server notices changes within 15 seconds.

### Accounts, channels and invite codes

Registration is closed by default: nobody can create an account on their own. Accounts come from three places:

1. **Administrators**: `user add`, the consoles, or the administration API.
2. **Invite codes**: someone signs up in an app with a code from a *registration channel* and the account joins that channel.
3. **Identity providers**: with `allow_signup`, the first sign-in with a ticket from a trusted provider creates the account; with `channel = "<name>"` in its `[[identity_provider]]` section, those accounts join that channel, and with `app_channels` the accounts of each app join the app's own channel (see [Accounts from another site](#accounts-from-another-site) and [`deploy/connect.toml`](deploy/connect.toml)).

With `settings set --registration open` anyone can sign up; a code is then optional and, when given, puts the account in its channel.

**Deleting an account.** People delete their own account from the app, wherever it came from: `DELETE /v1/me` with the session (`ControlApi::delete_account`; on Apple platforms `ConnectClient.deleteAccount(keychain:)`) answers 204 and removes, in one transaction, the account with its sessions, app devices and home nodes, the shares of those nodes and the shares it holds, its links to identity providers, and its pending enrollments, enrollment keys and challenges. Access ends as when its devices are removed one by one: relays drop its devices and nodes at once, other people's nodes drop its devices at their next sync, and its own nodes stop serving at theirs. The same identity at a provider that allows sign-up then starts a new, empty account. The audit log records `user.delete`; its records name accounts by id only and are kept until they age out. Without a valid session the answer is 401. The last enabled administrator is refused with 409 until another account is an administrator. Through the [internal API](#accounts-from-another-site), the operator's website removes the accounts of the people it deleted.

A channel decides, for the accounts in it, whether new ones may join (its sign-up switch, an optional account limit, whether it is disabled) and whether they get the data relay:

```sh
palveni-connect channel add early-access --max-accounts 50 --note "First testers"
palveni-connect channel invite early-access --uses 10 --days 30   # prints the code, once
palveni-connect channel invites early-access     # ids, uses, limits, expiry and state; never the codes
palveni-connect channel revoke ci_…              # by invite id
palveni-connect channel set early-access --data-relay true        # for its accounts that inherit
palveni-connect channel set early-access --signup false           # no new sign-ups; accounts stay
palveni-connect channel set early-access --disabled true          # no sign-ups, no data relay; accounts stay
palveni-connect channel set early-access --max-accounts none
palveni-connect user set dave --channel early-access              # or --channel none
palveni-connect channel list
```

**Invite codes** look like `7QK2-M9XD-4TPA`: 12 symbols of Crockford base32 (60 random bits), easy to type on a phone; case, spaces and hyphens do not matter, and O, I and L count as 0, 1 and 1. A code is shown once, when it is created; the server keeps only its SHA-256 hash. It opens an account while it is not revoked or expired, has uses left, and its channel is enabled, takes sign-ups and is below its account limit. Every code that fails any of these gets the same answer, so nobody can probe a code's state; the reason goes to the audit log. Sign-up attempts are counted before the code is checked, per client address and across all addresses, and the use is taken in the same transaction that creates the account. Apps read `invites` from `GET /v1/info` (true while some enabled channel takes sign-ups) to decide whether to show an invite-code field, and send the code as `inviteCode` with `POST /v1/auth/register`.

**Data relay per channel and per account.** While the operator switch is on, each account's mode decides:

| Account mode | Uses the data relay |
|---|---|
| `inherit` (the default) | when its channel grants it (the channel exists, is enabled and has `--data-relay true`), or when "open to every account" is on |
| `on` | yes, whatever its channel says |
| `off` | no, whatever its channel or "open to every account" say |

Changes to a channel take effect like changes to an account: running relays re-check within 15 seconds (at once through the administration API), nodes move to or from the data relay at their next sync, and new grants carry the new answer. A node shared with others still uses its owner's allowance. Databases from before channels are migrated in place: accounts that had an allowance are `on`, all others `inherit`. With `relay_from_ticket = true`, a provider's ticket sets its account to `on` when it grants the relay and back to `inherit` when it does not; an account an administrator set to `off` stays off. It is off by default, and then tickets never change the mode (the recommended setup, see [Accounts from another site](#accounts-from-another-site)).

With `[api] admin = true` the same is available over HTTP to administrators: `GET`/`POST /v1/admin/channels`, `PATCH /v1/admin/channels/{id or name}`, `GET`/`POST /v1/admin/channels/{id or name}/invites`, `DELETE /v1/admin/invites/{id}` (revoke), and `channel` / `dataRelayMode` in `PATCH /v1/admin/users/{id}`.

The web console is off by default. To use it, set both switches, open it for a while on the server, and reach it through an SSH tunnel rather than the open internet:

```toml
[api]
bind = "127.0.0.1:7270"
admin = true   # remote administration API
web = true     # web console at /admin, while opened on the server
```

```sh
palveni-connect settings set --web-console 1h   # or from the console's settings page
ssh -L 7270:127.0.0.1:7270 your-server   # then open http://127.0.0.1:7270/admin
```

With `web = true` the administration API follows the same window: outside it, `/v1/admin/*` answers 404 too. With `admin = true` alone (no web console), the administration API stays on as configured.

The web console is static, embedded in the binary, loads nothing from elsewhere, runs under a strict Content-Security-Policy, renders data as text only and keeps its token in the tab (no cookies).

## Accounts from another site

When the operator also runs a website with accounts of its own, its users can use Palveni Connect with those accounts, and the website can manage their access. Four pieces work together:

1. **The site as identity provider.** The site signs short-lived sign-in tickets (compact JWS with `alg: EdDSA`, valid at most 15 minutes, accepted once) with an Ed25519 key; the control server knows only the public key, from `[[identity_provider]]`. An app hands a ticket to `POST /v1/auth/exchange`. The first sign-in creates the account, named `<provider id>-<first 10 hex digits of SHA-256(subject)>` (with `-1`, `-2`… appended if that name is taken), without a password.
2. **A channel for its accounts.** With `channel = "site"` these accounts join a registration channel: its account limit and data-relay policy apply to them, and pausing its sign-ups stops new accounts while existing ones keep signing in. A provider that signs tickets for several apps can give each app a channel of its own with `app_channels`, keyed by the ticket's `app` claim: a new account joins the channel of the app its first ticket names. A ticket without an `app`, or for an app the table does not list, uses `channel` (no channel at all without one); it is never refused for that. Only new accounts are placed this way: existing accounts stay in their channel, whichever app signs in next. Provisioning through the internal API names no app and uses `channel`.
3. **Tickets without relay.** With `relay_from_ticket = false` (the default) tickets never change an account's data-relay mode. This is the recommended setup: relay access changes only through the internal API, so a leaked ticket key can create accounts and sign people in, but can never grant the data relay. (The server warns at start-up when the internal API is on and a provider still has `relay_from_ticket = true`.)
4. **The internal API.** The website looks up, prepares, lists, changes and removes these accounts and reads the relay figures, over the private network only.

```toml
[[identity_provider]]
id = "palveni-site"
public_key = "<64 hex characters>"
allow_signup = true
relay_from_ticket = false   # tickets never change the data-relay mode
channel = "site"            # create it first: palveni-connect channel add site
# A provider signing tickets for several apps: each app's new accounts join
# its own channel (create each first); other apps use `channel`.
# app_channels = { primuse = "primuse", viozi = "viozi" }

[internal]
bind = "10.0.0.57:7271"     # the control server's address on the private network
allow = ["10.0.0.0/24"]     # who may connect at all; private ranges only
```

```sh
palveni-connect channel add site
palveni-connect internal-token create palveni-site   # printed once: hand it to the website
```

In Docker, bind `0.0.0.0:7271` inside the container and publish the port on the private address only (`"10.0.0.57:7271:7271"` in `compose.yaml`). Docker's usual port publishing keeps the caller's address; if the allow-list still turns the website away, `RUST_LOG=palveni_connect_server=debug` logs the address the server sees for each refused connection.

**How the internal API is protected.**

- It does not exist without `[internal]`. It has a listener of its own, and the public API never serves its paths.
- The TCP peer address must lie in `allow`, which accepts only private, shared (100.64.0.0/10), loopback and link-local ranges; `bind` must be such an address too, or all addresses inside a container. Forwarding headers such as `X-Forwarded-For` are never looked at, so do not put a proxy in front of it. Connections from anywhere else are reset before a byte of them is read.
- Every request carries a service token (`Authorization: Bearer pci_…`), created on the server with `internal-token create`, stored only as a SHA-256 hash, and revoked with `internal-token revoke`, which takes effect at once. Session, node and edge tokens do not work here, and service tokens work nowhere else.
- Limits: request bodies up to 16 KiB, 10 seconds per request, 64 requests in flight, 600 requests per minute per token; an address that presents a bad token 30 times is refused until ten minutes after its first failure. JSON only, and no CORS: requests a browser marks (`Origin`, `Sec-Fetch-Mode`) are refused.
- Every change goes to the audit log as `internal:<token label>`, followed by `/<id>` when the request sends `X-Palveni-Actor: <id>`, the website's own id for the person who made the change (ASCII letters, digits and `._-@:+`, at most 64 characters; anything else becomes `_`).
- It reaches only accounts linked to an identity at a provider configured here (any other account answers 404, as an unknown one does), changes only their data-relay mode and whether they are disabled, and removes identities and accounts. Administrator accounts (refused with 403), registration and the web console stay on the server.

**Endpoints.** `{provider}` is an `[[identity_provider]]` id; `{subject}` is the website's id for the person (the ticket's `sub`, percent-encoded); `{id}` is an account id (`u_…`).

| Request | Does |
|---|---|
| `GET /internal/v1/identities/{provider}/{subject}` | the account, or 404 |
| `PUT /internal/v1/identities/{provider}/{subject}` | creates the account before the person's first sign-in, exactly as that sign-in would (201); returns the existing one (200) |
| `PATCH /internal/v1/identities/{provider}/{subject}` | `dataRelayMode` (`on`, `off` or `inherit`) and `disabled`, either or both |
| `DELETE /internal/v1/identities/{provider}/{subject}` | for a person the website deleted: when the identity is the only way into its account (no password, no other linked identity), deletes the account as `DELETE /v1/me` does, disabled or not; otherwise unlinks only the identity. 200 with `{"provider", "subject", "userId", "removed": "account"}` or `"removed": "link"`; 404 when the identity has no account (also on a repeated request) |
| `GET /internal/v1/accounts` | the accounts linked to a configured provider, newest first, a page at a time: `channel` (a channel name), `q` (part of the username, the account id, or an identity's subject), `limit` (1-200, default 50) and `cursor` (the previous page's `nextCursor`); answers `{"items": [...], "nextCursor": "…" or null}` |
| `GET /internal/v1/accounts/{id}` | one account as listed, or 404 |
| `PATCH /internal/v1/accounts/{id}` | as the identity `PATCH`: `dataRelayMode` and `disabled`; answers the account as listed |
| `DELETE /internal/v1/accounts/{id}` | deletes the account as `DELETE /v1/me` does, whatever other ways in it has, disabled or not; 200 with `{"id", "username", "removed": "account"}`; 404 when there is no such account (also on a repeated request) |
| `GET /internal/v1/stats` | the overview figures: accounts, nodes, devices, and every relay with its clients, heartbeat age, uptime, round trip and version |
| `GET`, `PATCH /internal/v1/settings` | `dataRelayEnabled`, the operator switch of the data relay |

An account comes back with its user id, username, channel, data-relay mode and effective data relay, disabled flag and times, its app devices (name, platform, last seen) and its nodes (name, online, last seen, services), never with addresses, tokens or keys. In the account list, each account has `id`, `username`, `channel`, `createdAt`, `lastSeenAt` (its latest tunnel, node sync or sign-in; `null` if none), the number of its app `devices` and `nodes`, `dataRelayMode`, `dataRelayEffective`, `disabled`, `isAdmin` and its `identities` at configured providers (`provider`, `subject`). Changes take effect like changes in the consoles: running relays re-check their connections at once, nodes move to or from the data relay at their next sync, and new grants carry the new answer. A ticket from a provider with `relay_from_ticket = false` leaves a mode set here as it is.

```sh
curl -sS -X PATCH http://10.0.0.57:7271/internal/v1/identities/palveni-site/42 \
  -H "Authorization: Bearer $PALVENI_INTERNAL_TOKEN" -H "X-Palveni-Actor: admin-7" \
  -H "Content-Type: application/json" -d '{"dataRelayMode":"on"}'
```

## What the server can see

Palveni Connect is built so that whoever runs the control server (its owner included) or takes it over cannot read or reach people's data.

| The control server stores | It does not store |
|---|---|
| usernames, password hashes, registration channels and invite codes (hashed) | anything carried by a tunnel: tunnels are end-to-end encrypted between app and node |
| device names, platforms and public keys, of app installs and home nodes | the passwords of Navidrome, SMB, WebDAV or any other service |
| node names, the ids, names and kinds of their services, and the relay each node homes on | where a service lives: its `target` address stays in `node.toml` on the node |
| shares: who may open which services of which node, until when | network addresses of home nodes, public or on the home network (older versions stored them; upgrading wipes them) |
| audit entries, when devices were last seen, and totals for the consoles | lock keys and device certificates |

Like every server, the control server and the relays see the address a connection comes from while it is open. They use it for rate limits in memory and do not store it, and logs at the default level name devices and nodes by key, never by IP address. One exception keeps no address either: while a node's code waits for approval (10 minutes at most), the database holds a hash of the node's network, keyed with a secret that exists only in the server's memory, to check where a short code is typed; it is erased when the code is approved.

**Without the node lock**, the control server is trusted to grant access: it signs the grants nodes accept. Whoever controls it, the operator or an intruder, could sign a grant for a device of their own and open a tunnel to any node that is not locked, reaching its services as far as the services' own passwords allow. They still cannot read anyone else's tunnels.

**With the node lock**, a node also requires a certificate from a lock key that only its owner holds. The control server can still withhold or revoke access, but it can no longer grant any. Apps can lock every node by default (see [Locked nodes](#using-it-from-another-project)):

- **at enrollment**: the setup command the app shows carries the lock's public key (`PALVENI_NODE_LOCK_KEYS`) next to the enrollment key, so the node is locked from its first start and the control server never takes part;
- **on first use**: a node that enrolled with the code it showed accepts one lock over the tunnel from a device the grant names as the owner's, within 30 minutes of enrolling. For those minutes this trusts the control server to say who the owner is; after the lock is set, nothing the server signs changes it;
- **afterwards**: only a request signed by a current lock key changes the lock, or local access to the node (`palveni-node lock set`, or `palveni-node lock reset` when the keys are lost).

## Isolation

Many people share one control server and its relays. None of them can reach another's traffic or nodes:

- **Relays forward only end-to-end encrypted packets.** Tunnels are QUIC between the app and the node; a relay sees ciphertext addressed to an endpoint key and holds no key that could open it.
- **Endpoints authenticate to relays with their own keys.** Every connection to a relay starts with the endpoint proving that it holds the key it claims. A relay hands packets for a key only to the connection that proved it, and marks everything a connection sends with that connection's key, so nobody can receive another person's traffic or send in their name; anything else pushed into a tunnel fails its encryption.
- **Accounts cannot see each other's nodes.** A node belongs to one account. Another account reaches it only through a share: only the shared services, only until the share ends. Nodes an account may not reach and nodes that do not exist both answer 404.
- **The node lock keeps even the operator out.** A locked node also requires a device certificate from its owner's lock key, which never reaches the server (see [What the server can see](#what-the-server-can-see)).
- **The data relay runs best on separate edge hosts.** An edge holds no database and no signing key, only its own token, and asks the control server whom to admit; a lost edge host gives away neither accounts nor the power to grant access.
- **Per-connection rate limits keep one user from starving others.** The signal relay allows 8 KiB/s per connection and the data relay 50 Mbit/s by default; a relay keeps only the newest connection of each endpoint, so parallel connections do not multiply the allowance.

## Security model

What each layer limits if something goes wrong:

1. **Traffic.** Tunnels are QUIC, end-to-end encrypted between the app and the node. Neither the control server nor any relay can read them.
2. **Service credentials.** A tunnel only provides reachability; Navidrome, SMB or WebDAV still ask for their own passwords. Keep them.
3. **A leaked database.** Passwords are Argon2id hashes; every bearer token and enrollment code is stored only as a hash. A short node code is small enough to recover from its hash, but it only counts on the node's network, which the database does not reveal; the full code (80 bits) is not recoverable.
4. **A stolen signing key.** Whoever holds it can sign grants and reach nodes without the lock (still stopped by layer 2). With the **node lock** on, a node also requires a device certificate signed by a lock key that lives only on the owner's devices, so the control server can still revoke access but can no longer grant it. The end-to-end tests `a_compromised_control_server_cannot_open_locked_nodes` and `a_forged_owner_grant_cannot_change_an_existing_lock` sign grants with the real server key and show they neither open a locked node nor change its lock.
5. **Attack surface.** The administration API and the web console are off by default; administration happens over SSH in the terminal console. Where the web console is allowed, it opens only for a limited time from the server itself. The internal API exists only with `[internal]`, on the private network, for allowed peer addresses with a service token. Containers run as a non-root user with a read-only root file system and no capabilities. Logins, sign-ups, invite codes, code approvals and device registrations are rate limited per account and per client address, and codes also across all addresses; password hashing runs on a bounded number of threads. A node's short code counts only on the node's network (see [Joining by code](#joining-by-code)). A home node's web page is off unless turned on (the NAS packages turn it on), answers only on its own machine and the home network, needs a setup code and then a password, and cannot change the node lock; through fnOS's gateway it takes the NAS's own sign-in, administrators only.
6. **Recovery.** Stop the server, remove `server.key` (a new one is created), re-enroll the nodes (they pinned the old key), and have people sign in again. Grants live at most 10 minutes.

Node lock in practice (apps do the same through the SDK):

```sh
palveni-connect-cli lock keygen --out ~/palveni-lock.key        # on your own computer
palveni-connect-cli lock sign --key ~/palveni-lock.key --device <device key> --days 365

# a new node, locked from its first start
PALVENI_NODE_ENROLL_KEY=pck_... PALVENI_NODE_LOCK_KEYS=<lock public key> palveni-node run
# a node that enrolled with its code, within 30 minutes (as its owner)
palveni-connect-cli lock set <node id> --lock-key <lock public key>
# rotate, add or remove keys, signed with a current one
palveni-connect-cli lock change <node id> --key ~/palveni-lock.key --lock-key <new public key>

# on the node itself
palveni-node lock status
palveni-node lock set <lock public key>   # local access always works
palveni-node lock reset                   # keys lost: unlock, the owner's app may lock it again within 30 minutes
```

The node keeps its lock in `lock.json` in its data directory. `[lock] keys` in `node.toml` still works and counts as local access: when that list changes, it replaces the lock.

## Install with an AI assistant

Pick the prompt that fits and copy it into an AI assistant that can run commands on that machine (for example over SSH). Each prompt has it ask for what it needs before changing anything.

| What you want | Prompt |
|---|---|
| Reach the services at home from the app when you are out, using the control server we run, `connect.palveni.com` | A. Home node (connect.palveni.com) |
| A home node that uses a control server you run yourself | B. Home node (your own control server) |
| Run your own control server: accounts and the signal relay, optionally the data relay and the web console | C. Control server |
| Add a relay in another region to an existing control server | D. Edge relay |

Two things to keep apart:

- **A home node only forwards.** It needs no public IP and opens no inbound port (unless you choose to forward one UDP port to it on your router, which makes direct connections succeed more often). It has no data relay and no web console: whether data may travel over a relay is decided by the control server, per account.
- **The data relay and the web console belong to the control server and edge relays**, and both are off by default. The data relay fits best on an edge relay; the web console is opened only when needed, and only through an SSH tunnel.

To use `connect.palveni.com`, sign in in the app first (for example with "Sign In with Primuse AI"), then install the node.

### A. Home node (connect.palveni.com)

````text
Please install the Palveni Connect home node (https://github.com/chenqi92/palveni-connect) on this
NAS (or Linux machine that stays on at home) with Docker, connected to the control server
https://connect.palveni.com. Follow these rules:
- Ask me first, do not guess:
  1. which services the app should reach, with their addresses and kinds (for example Navidrome at
     127.0.0.1:4533 is http, SMB at 192.168.1.10:445 is smb, Jellyfin at 127.0.0.1:8096 is http;
     kinds are http, https, smb, webdav, subsonic, tcp);
  2. the node's name;
  3. how it joins: with a one-time join key from the app (Settings > Palveni Connect > Add Node >
     create a join key; it starts with pck_; best when I am not near the node), or with the code
     the node shows in its log, which I then enter in the app;
  4. whether to lock the node from its first start (needs the lock public key the app shows);
  5. whether my router can forward one UDP port to this machine (direct connections from outside
     then succeed more often).
- Never print the join key or any other secret into the chat; pass the join key only as an
  environment variable on the first start.
- Leave the node's web page off (it is off by default) unless I ask for it; to see the node's state
  or its code, use docker exec -it <container> paln, or the log.
- The node forwards only the services I list. Open no inbound port except the UDP port forward I
  agreed to.
- Show me every file before writing it; tell me before running commands that change the system or
  the firewall.

Steps:
1. Check that Docker works. Look up the latest version at
   https://github.com/chenqi92/palveni-connect/releases and use the image
   palveni/palveni-node:<version>, not latest.
2. Open https://connect.palveni.com/v1/info and check that serverKey is
   80056095987ae92843531e29264996cd3f56d1da405c3369e61942b98930e87e; if it differs, stop and ask me.
3. In a working directory, write node.toml (see deploy/node.toml in the repository):
   control_url = "https://connect.palveni.com", data_dir = "/data", server_key = the value above,
   name = the node's name; one [[service]] section per service (id, name, kind, target);
   with the UDP port forward, add port = <that port>.
4. Start the container: host network (--network host), read-only root filesystem, all capabilities
   dropped, no-new-privileges, restart on boot; node.toml mounted read-only at
   /etc/palveni-node/node.toml and a volume at /data. With a join key, pass
   PALVENI_NODE_ENROLL_KEY; to lock it, pass PALVENI_NODE_LOCK_KEYS=<lock public key>.
5. Read the log: with a join key it should say it joined and is online; with a code, tell me the
   code (valid for 10 minutes): the first 8 symbols if my phone is on the same network as this
   machine, otherwise all 16. I enter it under Add Node in the app; then check that the log names
   my account as the one the node joined (if it names another, stop and tell me) and that the
   node is online. A node that joined with a code can be locked from the app within 30 minutes.
6. Once joined, remove the join key from the start configuration (it works once), recreate the
   container and check the node is still online.
Finally, report what you changed, what you verified and what you could not finish.
````

### B. Home node (your own control server)

````text
Please install the Palveni Connect home node (https://github.com/chenqi92/palveni-connect) on this
NAS (or Linux machine that stays on at home) with Docker, connected to a control server I run.
Follow these rules:
- Ask me first, do not guess:
  1. the control server's address (https://…) and its signing public key (64 hex characters,
     printed by palveni-connect key on the control server);
  2. which services the app should reach, with addresses and kinds (http, https, smb, webdav,
     subsonic, tcp);
  3. the node's name;
  4. how it joins: a one-time join key from the app (starts with pck_; point the app's server
     address at my control server first), a key from palveni-connect-cli enroll-key (either is
     best when I am not near the node), or the code the node shows in its log, which I enter in
     the app;
  5. whether to lock the node from its first start (needs a lock public key);
  6. whether my router can forward one UDP port to this machine.
- Never print the join key or any other secret into the chat; pass the join key only as an
  environment variable on the first start.
- Leave the node's web page off (it is off by default) unless I ask for it; to see the node's state
  or its code, use docker exec -it <container> paln, or the log.
- The node forwards only the services I list. Open no inbound port except the UDP port forward I
  agreed to.
- Show me every file before writing it; tell me before running commands that change the system or
  the firewall.

Steps:
1. Check that Docker works. Use the image palveni/palveni-node with the control server's version,
   not latest.
2. Open <control server>/v1/info and check that serverKey equals the signing key I gave you; if it
   differs, stop and ask me.
3. Write node.toml (see deploy/node.toml): control_url, data_dir = "/data", server_key, name, one
   [[service]] per service; with the UDP port forward, add port.
4. Start the container: host network, read-only root filesystem, all capabilities dropped,
   no-new-privileges, restart on boot; node.toml read-only at /etc/palveni-node/node.toml, a volume
   at /data; pass PALVENI_NODE_ENROLL_KEY and PALVENI_NODE_LOCK_KEYS as needed.
5. Check the log says it joined and is online (with a code, tell me the code: the first 8 symbols
   if my phone is on the same network as this machine, otherwise all 16; I enter it in the app,
   and you check the log names my account).
6. Once joined, remove the join key from the start configuration, recreate the container and check
   it is still online.
Finally, report what you changed, what you verified and what you could not finish.
````

### C. Control server

````text
Please install the Palveni Connect control server (https://github.com/chenqi92/palveni-connect),
a self-hosted connectivity service, on this Linux server with Docker. Follow these rules:
- Ask me first, do not guess:
  1. the control server's public domain name and the e-mail for its TLS certificate;
  2. registration: keep it closed (the default; only administrators create accounts), sign-up with
     invite codes only, or open sign-up;
  3. whether this server also runs the data relay (off by default; it fits better on an edge
     relay), and if so the per-connection limit (50 Mbit/s by default);
  4. whether I want the web console: off by default, opened on the server for 1 or 4 hours when
     needed, reached only through an SSH tunnel;
  5. whether my own website needs the internal API ([internal], on a private address only, open
     only to the sources I name);
  6. whether I want an edge relay or a home node set up later.
- Never print secrets (passwords, tokens such as pcs_/pcn_/pce_/pcj_/pck_/pci_, private keys) into
  the chat or into files other than the ones the service reads. Never disable TLS verification.
- Unless I explicitly ask, keep the remote administration API and the web interface off
  ([api] admin = false, web = false); if I ask for them, keep the API on 127.0.0.1 and reach it
  through an SSH tunnel. Unless I ask, do not add an [internal] section; if I do, publish it only on
  the private address I give and allow only the sources I give.
- Show me every file before writing it; tell me before running commands that change the system,
  the firewall or DNS.

Steps:
1. Check that Docker and Docker Compose are installed and that TCP ports 80 (certificates and
   captive-portal checks), 443, 3340, 3341 and UDP port 7842 are free; with the data relay also
   TCP 3350 and 3351. Use the image palveni/palveni-connect:<version> (latest release at
   https://github.com/chenqi92/palveni-connect/releases), not latest.
2. Set up a working directory from the files in deploy/: connect.toml, compose.yaml and certs/.
3. Get a TLS certificate for the domain (for example with certbot), put fullchain.pem and
   privkey.pem in certs/ readable by UID 1000, and set up renewal that restarts the container.
4. Fill in connect.toml: data_dir = "/data"; [api] bind = "0.0.0.0:7270" (published on the host's
   127.0.0.1 only); the [relay.tls] certificate paths; [relay.signal] public_url =
   "https://<domain>:3341"; add [relay.data] only if I want the data relay (public_url on 3351,
   bytes_per_second as I answered).
5. Put a TLS reverse proxy (Caddy or nginx) in front of 127.0.0.1:7270, serving https://<domain>.
   If that proxy also holds port 80, send the single path /generate_204 to 127.0.0.1:3340, or the
   app reports a captive portal. Then start it: docker compose up -d connect.
6. Create the first administrator with
   docker compose exec connect palveni-connect user add --admin <name>, letting me type the
   password. Install deploy/palc on the host (sudo install -m 755 deploy/palc /usr/local/bin/palc)
   so that typing palc opens the terminal console.
7. Apply my answers to questions 2 to 4:
   - registration: palveni-connect settings set --registration open|closed; for invite codes,
     create a channel (palveni-connect channel add <name>) and issue codes
     (palveni-connect channel invite <name> --uses 10 --days 30).
   - data relay: palveni-connect settings set --data-relay true turns on the master switch; then
     allow it per account or channel (palveni-connect user set <name> --data-relay on, or
     channel set <name> --data-relay true).
   - web console: when needed, palveni-connect settings set --web-console 1h opens it for an hour;
     run ssh -L 7270:127.0.0.1:7270 <server> on my computer and open http://127.0.0.1:7270/admin.
8. Verify: curl https://<domain>/v1/info returns the serverKey and the signal relay;
   docker compose logs connect shows no errors. Print the signing public key with
   docker compose exec connect palveni-connect key and remind me to keep it: home nodes and edge
   relays need it.
9. Remind me to back up the connect-data volume regularly (it holds the accounts and the signing
   key).
Finally, report what you changed, what you verified and what you could not finish, and tell me how
to invite an edge relay (prompt D) and connect a home node (prompt B).
````

### D. Edge relay

````text
Please deploy a Palveni Connect edge relay (https://github.com/chenqi92/palveni-connect) on this
Linux server with Docker, joined to a control server I already run. Follow these rules:
- Ask me first, do not guess:
  1. the control server's address (https://…);
  2. this edge relay's name and region (for example east-1, east), its public domain name and the
     e-mail for its TLS certificate;
  3. whether it carries the data relay (edge relays are the best place for it), and if so the
     per-connection limit (50 Mbit/s by default);
  4. the one-time join token (starts with pcj_): ask me to create it on the control server with
     palveni-connect edge invite <name> --region <region> (or press i on the Edge relays page in
     palc).
- Never print the join token or any other secret into the chat; pass the join token only as an
  environment variable on the first start.
- Show me every file before writing it; tell me before running commands that change the system or
  the firewall.

Steps:
1. Check that TCP 80 (certificates), 3340, 3341 and UDP 7842 are free and open to the internet
   (7842 is the clients' default; keep it); with the data relay also TCP 3350 and 3351. Use the
   image palveni/palveni-connect:<version>, the control server's version.
2. Get a TLS certificate for the domain into certs/, readable by UID 1000, with renewal that
   restarts the container.
3. Write edge.toml from deploy/edge.toml: control_url, [relay.tls], [relay.signal] public_url =
   "https://<domain>:3341"; with the data relay add [relay.data] (public_url on 3351,
   bytes_per_second as I answered), otherwise remove that section.
4. Start it like the edge service in deploy/compose.yaml (command
   relay --edge-config /etc/palveni-connect/edge.toml), passing PALVENI_EDGE_JOIN_TOKEN on the
   first start. If a reverse proxy holds port 80 here, send /generate_204 to 127.0.0.1:3340.
5. Once joined, remove the join token from the start configuration and recreate the container.
6. Verify: the Edge relays page in palc on the control server shows it online with heartbeats;
   curl <control server>/v1/info lists its address among the relays. Remind me that the data relay
   is used only after the master switch is on and accounts are allowed on the control server.
Finally, report what you changed, what you verified and what you could not finish.
````

## Development

```sh
cargo test --workspace                       # unit tests and end-to-end tunnels on localhost
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

### Releasing

Releases are started by hand: **Actions → Release → Run workflow**, with a version such as `0.2.0`. The workflow first runs every check and builds everything (the Apple XCFramework on macOS, both images on native amd64 and arm64 runners, the home node's static Linux programs with the Synology and fnOS packages on native x86_64 and aarch64 runners, its universal macOS program); only when all of it succeeds does it commit the version, tag `v<version>`, create the GitHub release with the XCFramework, the node packages and `SHA256SUMS`, attest where each file was built (`gh attestation verify <file> --repo chenqi92/palveni-connect`) and tag the images. The Synology and fnOS packages are built with plain `tar` (no vendor toolkit), checked by `scripts/package/check.sh` and installed, started and stopped the way DSM and fnOS would by `scripts/package/smoke.sh`; neither is signed by the vendor yet, nor is the macOS program notarized. A failed build leaves no tag, release or image tag behind. "Build only" runs the checks and builds without publishing anything.

Docker Hub needs a repository secret `DOCKERHUB_TOKEN` (an access token that may push); the user name is `palveni` unless the repository variable `DOCKERHUB_USERNAME` says otherwise. Without the secret the images go to GHCR only. New GHCR packages start private; make them public once in the package settings.

`crates/connect-tests` starts a control server, relays, home nodes and clients in one process and runs real QUIC tunnels through real relays: account isolation, joining nodes by code (short codes only on the node's network, full codes from anywhere, used codes), forged and borrowed grants, share scopes, revocation, the relay tiers and their switches, edge relays and their figures, the node lock (from the enrollment configuration, set by the owner's app, rotated, reset on the node), the web console's opening hours, services changed on a running node (names in Chinese, shares, removed services), the node's control socket (joining with the code, services, the lock as local access), and its web page (setup code, password, attempt limits, `Host` checks, requests from other sites, the page's own port never a service, the fnOS gateway's administrator check).

| Crate | Contents |
|---|---|
| `crates/connect-proto` | identities, grants, device certificates, proofs, wire frames, API types |
| `crates/connect-server` | control server, relays, edges, consoles, CLI |
| `crates/connect-node` | home node, `paln`, its web page |
| `crates/connect-ui` | what the consoles and web pages share: colours, banner, language, SVG pictures, stylesheet |
| `crates/connect-client` | client library and `palveni-connect-cli` |
| `crates/connect-tests` | end-to-end tests |

## License

[MPL-2.0](LICENSE).
