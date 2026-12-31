<div align="center">

<img src="packaging/icons/icon_256.png" alt="" width="96" height="96">

# Palveni Connect

**Reach your home services from Primuse, Viozi and LineBy through one node. Connect directly when possible and use a relay when needed and allowed.**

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
- **[One node for several apps](#one-node-for-several-apps)**. Enroll the node once under one owner. [Use an app access code](#connect-or-share-in-the-app), [invite a device on the website](#manage-an-existing-node-on-the-website) or [ask an AI assistant for help](#install-with-an-ai-assistant).
- **Edges in several regions.** Extra relays join with a one-time token; every endpoint measures its latency to all of them and homes on the nearest.
- **Accounts from your own site.** People who already have an account on the operator's website sign in with it; the website finds, lists, prepares, changes and removes their accounts (above all their data-relay access) through an internal API that only answers on the private network. See [Accounts from another site](#accounts-from-another-site).
- **The server never holds your content, nor where your home is.** Tunnels are end-to-end encrypted, and the control server keeps no network addresses of home nodes. The *node lock*, which apps can set on every new node, makes a node accept only devices certified by keys its owner holds, so the control server alone cannot open it. See [What the server can see](#what-the-server-can-see).
- **The admin web console is off by default.** Administrators manage relays and accounts from the server terminal. Even when configured, the console must be opened temporarily for 1 or 4 hours. Sharing through **My family** needs neither this console nor the node's LAN web page.
- **[Install a home node](#home-node)** on a Synology, fnOS, UGREEN or other NAS, or on Linux, macOS, Windows or Android. Add and edit services at any time and name them in any language.

## Contents

- [One node for several apps](#one-node-for-several-apps)
  - [Default server](#default-server) · [Self-hosted control server](#self-hosted-control-server)
  - [Scan or enter a code](#connect-or-share-in-the-app) · [Sent a code by mistake?](#manage-shares-and-troubleshoot)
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

## One node for several apps

Suppose Primuse already uses your NAS and you want Viozi to reach Jellyfin and LineBy to read books over WebDAV. **Keep the existing node and its owner account.** Add any missing services on that node, then connect each app separately. We recommend home node [0.4.1](https://github.com/chenqi92/palveni-connect/releases/tag/v0.4.1) or later. The default control server is `https://connect.palveni.com`.

**Can someone sign in as me with a code?** No. Scanning only fills the field. After they apply, you still have to approve the request. The receiving device keeps its own account and can connect only to approved services. Ownership, account management rights, app subscriptions and media passwords stay with you. Relayed traffic uses the node owner's allowance.

Check the **control server address** in the app. If you installed a home node on your NAS and kept the default address, follow [Default server](#default-server). If your node and apps use a separate server run by you or another operator, follow [Self-hosted control server](#self-hosted-control-server). Codes work only within one control server. New here? [Add your first node](#add-your-first-node).

### Default server

1. **Keep the original app signed in.** In Primuse, check that you own the node and it has the services you need. In Viozi or LineBy, choose **Turn On Remote Access**. Existing users can also use their usual sign-in method.
2. **Refresh the target app's node list first.** If the service is there, select it. A generated username is normal. The identity service issues a ticket for each app. Connect creates the account on first sign-in and reuses that identity later. No separate password is needed. Apps using the same Apple Account can have different Connect accounts.
3. **Need access?** Open **Node Sharing** in the original app to [issue a code and approve the request](#connect-or-share-in-the-app). To give Viozi access only to Jellyfin, use **Share with Someone Else** and select just Jellyfin. On a single phone, copy the code and switch apps.
4. **No option to issue a code?** [Invite the device](#invite-another-app-or-family-member) from **My family** in [Palveni Account](https://palveni.com/account?tab=connect). If the owner account is missing, [link it first](#manage-an-existing-node-on-the-website). Pairing lets the website manage nodes and sharing while each app keeps its sign-in. Keep the website pairing code private.

### Self-hosted control server

1. Select the same server the node joined in both apps. On a custom server, Primuse, Viozi and LineBy use the username and password supplied by the operator. The official website and one-tap sign-in do not manage this server.
2. **Already signed in as the owner in both apps?** Refresh and select the service. Skip invitations and enrollment. Use this account only on your own devices because it has management privileges. Locked nodes still require trusted device certificates.
3. **Using separate accounts or inviting family?** Have the recipient sign in to their own regular account. The owner can [choose services, issue a code and approve](#connect-or-share-in-the-app) without setting up a website. Ask the operator for a separate account if needed. Keep the owner's password private.
4. **Older control server?** Use the operator's family management site if available. Otherwise ask the operator to update the control server, keeping its data volume, configuration and node ownership. Updating only the NAS node will not enable app codes.

### Connect or share in the app

**Requirements** — Use control server **0.4.2 or later** and two apps with access code support. Server releases, the hosted service and the apps update separately. Check the `version` field at `/v1/info` on your control server and look for the corresponding options under **Node Sharing** in each app.

If the options are missing, check that you own a node with services and use a regular account. Admin and device test accounts cannot issue codes. For older sessions missing a device binding, sign in again and register this device.

1. **Choose the scope** in **Palveni Connect › Node Sharing** on the owner's iPhone, iPad or Mac. Each code works once for one device.
   - **Connect My Other App or Device** (`ME-`, 5 minutes) covers all current services on all your own nodes with services. It excludes nodes shared with you and anything added later. Use this only for your own devices.
   - **Share with Someone Else** (`SH-`, 24 hours) lets you expand one node, select specific services and choose 1, 7 or 30 days or **Until revoked**. Choose **Create Sharing Code**. Use this for your own apps too if you want to limit access. A fixed duration starts at code creation.
2. **Request access.** Sign in with the recipient's own account on the same server. Open **Node Sharing**, choose **Scan QR Code** or enter the entire code including its prefix, then select **Request Access**. Scanning only fills the field. Enter the code manually on Apple TV, when switching apps on one phone or if the camera is unavailable. Leave **Add Node** alone.
3. **Verify on the original device.** Keep Node Sharing open on both sides. Match the six digits, account, app, device, services and expiry. Approve personal access only for a device you control. Select **Verify and Allow** and authenticate on the issuing device using Face ID, Touch ID or its passcode or password. Both modes require verification. No Connect password is needed. Cancel unfamiliar, misdirected or mismatched requests. If verification is unavailable, set up device authentication or use a website invitation.
4. **Locked nodes require local approval too.** Before the code expires, [approve on each locked node](#approve-on-a-locked-node), checking the request ID and recipient fingerprint. Unlocked nodes become available after the original device approves. If lock status is unknown, bring the node online and let it sync.
5. **Check or revoke access.** Refresh, return to the node list, select a service and sign in with its own credentials. Under **Authorized Devices**, the owner can choose **Revoke Device Access** for one device on one node. Other devices retain their grants. Approving again replaces that device's scope and duration on that node. Select every service you want to keep.

### Add your first node

1. Open **Palveni Connect** from the music sources in Primuse, media sources in Viozi or book sources in LineBy. Choose **Turn On Remote Access** or sign in with an existing account. Pick one account to own the node.
2. [Install the home node](#home-node) on a device that stays on. Display its enrollment code on the node's Account page or press `c` on the Account tab in `paln`. In the owner's app, choose **Add Node** and enter the code within 10 minutes. Use the first 8 characters on the same network or all 16 anywhere. For a headless install, you can instead generate a one-time enrollment key (`pck_…`) under **Add Node** in the owner's app and use it on first boot within one hour.
3. On the node's Services page, add each service with the address and port the node can reach. For example, use `127.0.0.1:8096` for Jellyfin listening on the same NAS or the other machine's LAN address and port if it runs elsewhere. Check that the app shows the node online with the right services.
4. Select a service to add a source, or choose the node and service in an existing source's **Palveni Connect** settings. Sign in to the media or file service as usual. If you only use the owner's account, you're done.

### Manage an existing node on the website

1. Sign in to [Palveni Account › Palveni Connect](https://palveni.com/account?tab=connect), verify your email if prompted and open **My family**. If the owner account and node are already listed, [create an invitation](#invite-another-app-or-family-member).
2. In the **owner's app**, open **Palveni Connect › Node Sharing › Link Website Account**. Enter the 16-character pairing code under **Link app** on the website. Return to the device that generated the code, check the website account and choose **Confirm Pairing**. Finish within 5 minutes.
3. Refresh **My family** and look under the owner's account. One website account can manage several app accounts. Link each separately. Ownership and sign-in stay the same. For a node that hasn't joined any account yet, you can also choose **Add node** under the intended account on the site. The site always requires the node's full 16-character enrollment code.

### Invite another app or family member

1. **Owner, on the website** — Find the node in **My family**, choose **Share** and select only the services needed. Choose **Another app** for yourself or **Family member** for someone else. Select 1, 7 or 30 days or **Until revoked**, then **Create invitation**. Give the one-time code to the recipient privately and keep the site open for review.
2. **Recipient, on the device you'll use** — In the target app, sign in to a different Connect account on the same server. Open **Palveni Connect › Node Sharing**, enter the full 16-character one-time invitation code from the site and choose **Request Access**. Receiving a share requires no website pairing. Keep **Waiting for owner approval** open to show your device fingerprint.
3. **Owner, review the request** — Refresh the site. Check the applicant, app, device name, fingerprint, services and expiry. Compare the fingerprint with the one on the requesting device. For an unlocked node, choose **Approve** and confirm. For a locked node, [approve locally](#approve-on-a-locked-node). Reject any mismatch. **Confirm Pairing** in the owner's app only links the website.
4. **Recipient, verify access** — Refresh **Node Sharing**. Once you see **Access granted**, return to the node list, select the shared service and add or link a source. Sign in with the service's own credentials. Switch to mobile data or another outside network and try playing or reading something.

**Invitation and access deadlines are separate.** Both the request and approval must happen before the deadline shown on the site, up to 5 minutes for **Another app** or 24 hours for **Family member**. Each code works once for one device. Invite and approve each additional device separately. A new approval for the same device on that node replaces its previous service list and expiry. Select every service you want it to keep.

| Code | Where to enter it |
|---|---|
| App-generated personal code (`ME-`) or sharing code (`SH-`) | Scan or enter it in **Node Sharing**, then verify on the issuing device |
| Enrollment code shown by the node | **Add node** in the owner's app or on the site, once when enrolling |
| Pairing code from the owner's app | **Link app** on the site, then confirm on the original device |
| Invitation code created with **Share** on the site | **Node Sharing › Request Access** in the recipient's app |
| Registration invite from a server administrator | Connect sign-up only |

### Approve on a locked node

Run these commands on the node with the configuration and data directory it uses. Review the request first. Replace `fi_…` with the complete **invitation ID** from the list (app requests start with `fa_`) and the path with the **private lock key file** matching a public key this node already trusts. When prompted, type the fingerprint shown on the requesting device.

```sh
palveni-node sharing list
palveni-node sharing approve fi_… --key /path/to/owner-lock.key
```

With the [NAS Compose template](deploy/node-compose.yaml), run `docker exec -it palveni-node palveni-node sharing list`. Prefix the approval command with `docker exec -it palveni-node` too. Use a path readable inside the container for `--key`. If needed, mount just that file read-only for the approval. If you only have the public key or lack CLI access, contact the node administrator who holds the private key. Keep the lock in place. If the site reports an unknown lock status, update the node, let it come online and sync, then refresh.

### Manage shares and troubleshoot

| What happened | What to do |
|---|---|
| Sent the wrong code or got an unfamiliar request | Choose **Cancel** on the issuing device. For website invitations use **Cancel invitation** or **Reject**. Verify the receiving device yourself. System authentication confirms your approval but cannot identify the intended recipient for you. Decline any mismatch. |
| Already approved by mistake | In **Node Sharing › Authorized Devices**, revoke the device on each affected node. Cancel any remaining local approvals separately. The server stops issuing grants and the node closes affected connections on its next sync. Revocation cannot recall downloaded files. |
| Still waiting after scanning | Choose **Request Access** on the receiving device. Refresh and verify on the device that issued the code. Set up a device passcode if needed. If you lose access to that device, let the code expire and issue another from an authorized device. |
| Invalid code or adding a second device | Check the server, code type and prefix. A claimed, canceled or expired code cannot be reused. Issue a fresh code and finish approval before the deadline. Code expiry does not end an approved grant. |
| Only some personal nodes work | Unlocked nodes can work immediately after approval. [Approve each locked node locally](#approve-on-a-locked-node). Services added later need a new approval. |
| Need to limit file access | Give each person an account in the media or file service with the appropriate folders and read/write permissions. A service without its own sign-in may expose content as soon as a device can connect. |

- **End access on the website.** The owner can cancel an unused invitation, reject a request or choose **Revoke access** for an active share. Recipients who link their account can choose **Shared with me › Leave share**. Revoking or leaving affects every device on the receiving account for that share. **Unlink app** ends website management only. Existing shares remain active.
- **Missing node or service.** Check the owner account, the server selected in the target app and which device applied. Check that the node is online and the service was added and selected. Ask for a fresh invitation if the code expired or was used. If you're signed in as the owner, just refresh the node list.
- **Listed but unreachable.** Check the service address, port, protocol and credentials, then this device's approval, share expiry and app access. Invitations grant no extra app entitlements or data relay access. If a direct path fails, check the [node owner's relay limits](#relay-usage-and-concurrency).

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
    Control-->>App: signed grant (up to 10 min) + node key and available relays
    App->>Relay: QUIC handshake to node N (via relay)
    Relay->>Node: forwards ciphertext
    App-->>Node: inside the encrypted connection: our addresses
    App-->>Node: both sides send to each other's addresses
    Note over App,Node: QUIC moves to the direct path, the relay drops out
    App->>Node: hello + grant, then one stream per TCP connection
    Node->>Node: verify grant offline, forward to 127.0.0.1:4533
```

1. Every app install and every home node owns an Ed25519 key; the public key is its address.
2. The home node reports its relay choices and services to the control server. It never reports its network addresses.
3. The app requests a **grant** from the control server. After checking the account, app, device and service scope, the server signs a grant naming the node, device key, allowed services and relay permission. It lasts up to 10 minutes, capped by share and app access expiry.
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
    A["Apps<br/>Primuse, Viozi, LineBy"]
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

**Relay tiers.** The signal relay limits each connection to 8 KiB/s by default, enough to set up connections. The data relay limits each connection as well, to 50 Mbit/s by default (`bytes_per_second` and `burst_bytes` under `[relay.data]`, on the control server and on edges alike; `"unlimited"` turns the limit off), so a few heavy users cannot crowd out everyone else. It admits only accounts with an allowance, their own or their registration channel's (and people a node with an allowance was shared with, using the node owner's allowance), and only while the operator has switched it on. A grant carries a `relay` flag; without it the node serves streams only over a direct path. Nodes use the data relay when available and allowed. See [Relay usage and concurrency](#relay-usage-and-concurrency).

**Edges and route selection.** An edge joins once with a one-time token (`palveni-connect edge invite`), then reports every 10 seconds; only enabled edges that reported recently are listed. Endpoints measure their latency to every listed relay and home on the nearest, with hysteresis, so a node and a phone in different places each pick their own closest relay, without DNS-based routing. Apps and nodes [select a control entry automatically](#several-entries) for the default service and can try a backup signal relay when available.

**Accounts and isolation.** Nodes join an account by code (the node shows `KX7M-4QPD-9WTH-C3NB`, the owner types it into a signed-in app, so the node never sees a password) or with a one-time key for headless installs. On the node's own network the first 8 symbols are enough; from anywhere else the app needs all 16, so guessing a short code does not take someone's node from afar (see [Joining by code](#joining-by-code)). Registering a device or a node requires a signature over a single-use challenge. Shares name services and may expire; withdrawing a share, removing a device, or disabling or deleting an account produces revocations that nodes pick up within one sync (15 seconds) and that close live tunnels. Missing nodes and nodes outside your account’s access both return 404. Expired app access or a session and device belonging to different apps can return 403 on grant requests. Bearer tokens have distinct prefixes, live in separate tables and are stored only as hashes.

## Related projects

| Project | What it is | How it uses Palveni Connect |
|---|---|---|
| [Primuse](https://github.com/chenqi92/primuse) | Music player for iOS, macOS and Apple TV with NAS, media-server, cloud-drive and WebDAV sources | a remote-access option per source: reach a home Navidrome, Jellyfin, SMB or WebDAV server through a node |
| Viozi | Video player | reach Jellyfin and other media libraries through the same node |
| LineBy | Reading app | the same home node for reaching library services |
| Palveni Server | Self-hosted media server | shares the Ed25519 key file format (`palveni-ed25519-secret-v1:`); do not reuse one key file for both |
| [iroh](https://github.com/n0-computer/iroh) | QUIC transport with direct connections, relays and multipath | the transport underneath; Palveni Connect adds accounts, grants, sharing, relay tiers and edges |

## Using it from another project

The source address of a media server does not change. Palveni Connect becomes one more way to reach it, next to "direct" and vendor tunnels such as Synology QuickConnect.

1. **Configuration.** In the source editor, add a remote-access option "Palveni Connect" and store only the node id and the service id (for example node "Home NAS", service `navidrome`). The node keeps the real target address.
2. **At run time.** Open a tunnel and forward the service to a loopback port, then point the existing client code at `http://127.0.0.1:<port>`. Nothing else in the networking code changes.
3. **Route choice.** Keep preferring the LAN address at home; use the tunnel when away. `Tunnel::path()` says whether traffic is direct or relayed, so the app can lower the bitrate on a relay.
4. **Devices and sharing.** Generate a key per app install and keep it in the keychain. Register the device in the current session after sign-in (`ControlApi::register_device`) before listing its nodes. For cross-app access, [request a share](#website-management-of-home-nodes). Keep device IDs, sessions and keys separate for each app.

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
    let node = api.nodes().await?.into_iter()
        .find(|node| node.services.iter().any(|s| s.id == "navidrome"))
        .expect("a Navidrome service available on this device");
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
.package(url: "https://github.com/chenqi92/palveni-connect", exact: "0.4.3")
```

The tvOS Simulator slice is arm64 only: Rust ships no prebuilt standard library for x86_64 tvOS simulators. A tvOS app target (and a test target hosted by it) sets `EXCLUDED_ARCHS[sdk=appletvsimulator*] = x86_64`, or generic tvOS Simulator builds fail to link. Devices and the iOS Simulator are not affected.

**Locked nodes.** A locked node admits a device only with a certificate from one of its owner's lock keys, so apps should lock every node by default:

1. Make the owner's lock key once (`lock::generate_lock_key`; on Apple platforms `DeviceKeychain.lockKeyCreatingIfNeeded()`, which keeps it in the iCloud Keychain so all of the owner's devices have it). It never goes to the control server.
2. Certify the owner's devices (`lock::certify_device`, `signDeviceCertificate` or `ConnectClient.certifyThisDevice(with:label:)`) and present certificates with `set_certificates`. The owner signs a scoped certificate when [approving a guest device on a locked node](#approve-on-a-locked-node).
3. To lock a node from its first start, supply both `PALVENI_NODE_ENROLL_KEY` and `PALVENI_NODE_LOCK_KEYS=<lock public key>`. A node enrolled by code accepts one initial lock from its owner's device over the tunnel within 30 minutes (`Connector::lock_node` / `ConnectClient.lockNode`).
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

**Read-only control server containers.** Keep the persistent `/data` volume and the temporary `/tmp` mount for `connect` in [`deploy/compose.yaml`](deploy/compose.yaml). For an older Compose file, add `tmpfs: ["/tmp:rw,noexec,nosuid,nodev,size=8388608,mode=1777"]` under the `connect` service and recreate that service with the same project and volume. This gives SQLite room for temporary journals on images that need them when deleting accounts with nodes or pending pairings.

```sh
# Control server (relays need a real TLS certificate in deploy/certs)
docker compose -f deploy/compose.yaml up -d connect
docker compose -f deploy/compose.yaml exec connect palveni-connect user add --admin admin
docker compose -f deploy/compose.yaml exec connect palveni-connect console

# Edge relay in another region (token from `palveni-connect edge invite east-1 --region east`)
PALVENI_EDGE_JOIN_TOKEN=pcj_... docker compose -f deploy/compose.yaml --profile edge up -d edge

# Home node. Edit deploy/node.toml first and list only the services you want
docker compose -f deploy/compose.yaml --profile node up -d node
docker compose -f deploy/compose.yaml exec node paln  # press c on Account for a code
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

- **Default service.** Enter only `https://connect.palveni.com`. Apps and home nodes probe `/v1/info` at built-in entries and use the first responder with the pinned signing key. They probe again after a network change. Keep the canonical address and the original enrollment.
- **Self-hosted service.** Only supplied addresses are used. Apps can specify trusted alternates for the same control server with `ConnectClient.withAlternates` (Swift `ConnectClient.restore(controlURL:alternateURLs:keychain:)`). Alternates receive the session. Reads and requests for fresh grants can retry on some network failures. Writes that may have reached the server are never replayed automatically. A home node's `control_url` must match its enrollment.
- **Backup signaling.** Separately, when the server lists at least two signal relays and the node uses signaling, it can maintain a second signal connection. If dialing fails, the app can request a fresh grant and try the backup. This gives no additional data relay access and takes no extra concurrency slot.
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
- **On the website**, use all 16 characters on any network. Select the owner account in **My family** first. To use an existing node in another app, [send a sharing invitation](#invite-another-app-or-family-member).
- **For a node you are not near**, an enrollment key (`pck_…`, created in an app or with `palveni-connect-cli enroll-key`) is still the better way: nobody needs to read a code off the node, and the setup command can lock the node from its first start.

Case, spaces and dashes do not matter. A short code typed on another network is refused with 403 `different_network` (`ClientError::DifferentNetwork`; in Swift `ConnectError.DifferentNetwork`), a wrong or expired code with 404. A code that already added its node returns that node again to the same account (a retried request) and answers any other account with 409 `code_used` (`ClientError::CodeUsed`, `ConnectError.CodeUsed`): someone else got there first. The node prints the account it joined; if that is not yours, delete `node.key` and `node.json` from its data directory and enroll it again. Every attempt, short or full, counts against the same limits: per account, per address and across all accounts.

Devices on one home network can still look like different networks to the control server: one reaching it over IPv4 and the other over IPv6, a phone on mobile data, a control server on the home network itself (it sees each device's private address), or a control server restarted since the code was shown. The full code works in all of these. Behind a reverse proxy, set `client_ip_header` under `[api]`: otherwise every client seems to come from the proxy, and short codes would work from anywhere.

Older nodes print the 16 symbols as they receive them; typed in full, they work from anywhere. Older clients send what is typed and see `different_network` as a plain 403 refusal (`Forbidden`) and `code_used` as a 409 server error, both with the server's message.

## Home node

Install `palveni-node` on one always-on machine that can reach your services. Pick the package for your platform from [Releases](https://github.com/chenqi92/palveni-connect/releases). When upgrading an existing node, keep its configuration and data directory. Check the owner, node ID and service list after the upgrade, then [share with another app or family member](#manage-an-existing-node-on-the-website).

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
| macOS 13+ | desktop `palveni-node-<version>-macos-universal.dmg` or CLI `.tar.gz` | menu bar and window, or `paln` and the local web page |
| Windows 10/11 x86_64 | `palveni-node-<version>-windows-x86_64-setup.exe` or portable `.zip` | open `PalveniNode.exe` for the window and system tray, or `palveni-node.exe` and `paln.exe` for the CLI |
| Android 8.0+ (spare phone / TV box) | `palveni-node-<version>-android.apk` | Built-in app UI (overview, services, account, logs, local node lock & keep-alive center) |
| Docker on a server | `palveni/palveni-node`, [`deploy/compose.yaml`](deploy/compose.yaml) | `docker compose exec node paln`, or [`deploy/paln`](deploy/paln) on the host |

A new node waits for you to display an enrollment code or enter a one-time key (`pck_…`) in `paln` or the management page. With `PALVENI_NODE_ENROLL_KEY` set, it joins on the first start. Continue with [Add your first node](#add-your-first-node).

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

1. In UGOS Pro, open **Docker › Project › Create** and paste [`deploy/node-compose.yaml`](deploy/node-compose.yaml). The template also works on Synology Container Manager and other Docker NAS devices. Before deploying, change the example image to a version that supports sharing approvals, e.g. `image: palveni/palveni-node:0.4.3`.
2. Get the **web setup code** from the container log. Open `http://<NAS>:7272` on the LAN to set a password. On the Account page display the separate **node enrollment code**, follow [Add your first node](#add-your-first-node) and add services. You can also use `docker exec -it palveni-node paln`. Keep port 7272 off the public internet.
3. To upgrade, update the image and redeploy the original project with its existing `/data` mount and control URL. Compare the node ID, owner, services and online status before and after with `docker exec palveni-node palveni-node status`.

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

For the desktop app, open the `.dmg`, drag **Palveni Node** to Applications and run it. Open the window from the menu bar. To run before anyone signs in, choose the CLI installation below. Use one installation per node.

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

### Relay usage and concurrency

The operator enables data relaying. All nodes belonging to **one owner account** and all devices using those nodes share its allowance across apps, family members and regions. When limits are set, **My family** shows usage under the owner account.

```sh
palveni-connect user quota alice                                            # view usage and limits
palveni-connect user quota alice --monthly-bytes 50000000000 --concurrent 3  # 50 GB, 3 grants
palveni-connect user quota alice --concurrent none                          # remove just the concurrency limit
```

- Nodes estimate service data sent and received over the data relay each calendar month (UTC+8). Direct traffic is excluded. Each unexpired relay authorization for a node and client device pair occupies one slot. Renewals and changes of edge for that pair share the slot. Stopping playback may leave it occupied until the grant expires.
- Omitted options keep their values. Use `none` to clear a limit or `0` to allow zero usage. Clearing the monthly limit also clears its usage counter. Update nodes and check that they sync before applying limits. If a limit is reached or a limited node can't report usage, new connections can still try a direct path.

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
- Account management covers accounts linked to configured identity providers. The family API also handles accounts whose owners explicitly delegated management. Administrator accounts, registration and the web console remain under server administration.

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

### Website management of home nodes

On a self-hosted server, several apps can sign in as the same owner, register their own devices and select existing services. App access codes work without a website. For website management, integrate your own site with the family API below. Primuse, Viozi and LineBy show **Link Website Account** only on the default service. Your site can directly manage ordinary accounts that sign in through it. Delegation from other accounts also requires a client supporting your site's pairing flow.

We recommend upgrading the control server and home nodes together to 0.4.1 or later. Use the internal credentials above from the website backend. Append the paths below to `/internal/v1/family/{provider}/{subject}`. Use the returned Connect account ID for `{account}`. The website sign-in account (`direct: true`) appears automatically. A website identity can also manage up to 20 delegated app accounts. Each app account can delegate to one website identity at a time.

| Website backend request | Purpose |
|---|---|
| `GET` the base path | List accounts, nodes, invitations, outgoing and received shares and relay usage |
| `POST /claim` | Claim an app pairing code with `{"code":"…","displayName":"Alice"}`. Wait for confirmation in the original app |
| `DELETE /{account}` | End delegation, keeping the account and shares. Excludes direct sign-in accounts |
| `POST /{account}/enroll` | Add a new node with `{"code":"…"}` using the full 16-character enrollment code |
| `POST /{account}/invites` | Send e.g. `{"kind":"app","nodeId":"…","services":["video"]}`. Use `member` for family. Select at least one existing service ID and optionally set `accessUntil` (Unix seconds). The one-time code is returned only on creation |
| `POST /{account}/invites/{id}/approve` | After review, send `{}` for an unlocked node. For `approvalMode` of `node`, [approve locally](#approve-on-a-locked-node). For `unknown`, check the lock first |
| `DELETE /{account}/invites/{id}` | Cancel an invitation or reject the request |
| `DELETE /{account}/shares/{id}` | Revoke as owner or leave as recipient |

Apps use their own sessions on the public API.

- On updated servers, `GET /v1/family/access` returns owned nodes, outgoing requests, incoming checks and device grants. Use `POST /v1/family/access` with `op` set to `personal` or `guest` to issue a code, `claim` to request access, `confirm` to approve, `cancel` to cancel or `revoke` to withdraw a device grant. Claims and approvals are bound to the session's registered device. Approval requires signatures from the issuing device and an independent key protected by system authentication. The owner session stays on the original device.

- Create a pairing code with `POST /v1/family/invites` and `{"kind":"web"}`. After the site claims it, check the website user in the original app and send `{}` to `POST /v1/family/invites/{id}/approve`. This endpoint only confirms website pairing.
- Recipients send `{"code":"…","deviceId":"…"}` to `POST /v1/family/claim`. Match the invitation ID in `claims` from `GET /v1/family?deviceId=…`. When `shareId` appears, refresh the nodes and pass the returned `certificates` to the client. Refresh certificates after restoring a session too.
- The older `POST /v1/nodes/{id}/shares` grants account-wide access. Overwriting the same share through it clears per-device restrictions.

### Access by app

`app_channels` chooses a registration channel for new accounts only. To restrict an existing identity to specific apps, the website backend sends `{"enabled":true}` to `PUT /internal/v1/identities/{provider}/{subject}/apps/{app}`, optionally with `expiresAt` (Unix seconds). Send `{"enabled":false}` to disable that app.

**After the first write, only explicitly enabled, unexpired apps can use this account.** Check that tickets carry the correct `app` claim and configure every app that should keep access. For both owned and shared nodes, grant issuance checks the sign-in identity, app and registered device. Ordinary self-hosted password accounts without this policy continue to work as before.

## What the server can see

Palveni Connect is built so that whoever runs the control server (its owner included) or takes it over cannot read or reach people's data.

| The control server stores | It does not store |
|---|---|
| usernames, password hashes, registration channels and invite codes (hashed) | anything carried by a tunnel: tunnels are end-to-end encrypted between app and node |
| device names, platforms and public keys, of app installs and home nodes | the passwords of Navidrome, SMB, WebDAV or any other service |
| node names, service IDs, names, kinds and selected relays | service `target` addresses, kept in the node's configuration or service list |
| shares: who may open which services of which node, until when | network addresses of home nodes, public or on the home network (older versions stored them; upgrading wipes them) |
| website delegations, requesting devices, public lock keys and certificates signed on locked nodes for shared devices | private node identity keys and the owner's private lock keys |
| audit entries, last seen times, relay usage and limits | media files and library contents |

Like every server, the control server and the relays see the address a connection comes from while it is open. They use it for rate limits in memory and do not store it, and logs at the default level name devices and nodes by key, never by IP address. One exception keeps no address either: while a node's code waits for approval (10 minutes at most), the database holds a hash of the node's network, keyed with a secret that exists only in the server's memory, to check where a short code is typed; it is erased when the code is approved.

**Without the node lock**, the control server is trusted to grant access: it signs the grants nodes accept. Whoever controls it, the operator or an intruder, could sign a grant for a device of their own and open a tunnel to any node that is not locked, reaching its services as far as the services' own passwords allow. They still cannot read anyone else's tunnels.

**With the node lock**, a node also requires a certificate from a lock key that only its owner holds. The control server can still withhold or revoke access, but it can no longer grant any. Apps can lock every node by default (see [Locked nodes](#using-it-from-another-project)):

- **At enrollment.** Set `PALVENI_NODE_LOCK_KEYS` locally on the new node with public lock keys only. Check that the owner's devices can present certificates first. You'll need the corresponding private key to approve sharing requests later.
- **on first use**: a node that enrolled with the code it showed accepts one lock over the tunnel from a device the grant names as the owner's, within 30 minutes of enrolling. For those minutes this trusts the control server to say who the owner is; after the lock is set, nothing the server signs changes it;
- **afterwards**: only a request signed by a current lock key changes the lock, or local access to the node (`palveni-node lock set`, or `palveni-node lock reset` when the keys are lost).

## Isolation

Many people share one control server and its relays. None of them can reach another's traffic or nodes:

- **Relays forward only end-to-end encrypted packets.** Tunnels are QUIC between the app and the node; a relay sees ciphertext addressed to an endpoint key and holds no key that could open it.
- **Endpoints authenticate to relays with their own keys.** Every connection to a relay starts with the endpoint proving that it holds the key it claims. A relay hands packets for a key only to the connection that proved it, and marks everything a connection sends with that connection's key, so nobody can receive another person's traffic or send in their name; anything else pushed into a tunnel fails its encryption.
- **Each node has one owner account.** Other accounts can access only the services shared with them. Devices approved through family invitations have individual scopes and deadlines.
- **Locked nodes also check device certificates.** The owner signs locally with a trusted private lock key. The control server can deliver the certificate to the approved device. The private key stays local (see [What the server can see](#what-the-server-can-see)).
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

# Set ENROLL_KEY locally to the one-time key and LOCK_PUBLIC_KEY to the public key printed by keygen
PALVENI_NODE_ENROLL_KEY="${ENROLL_KEY:?}" PALVENI_NODE_LOCK_KEYS="${LOCK_PUBLIC_KEY:?}" palveni-node run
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

Copy one complete prompt. A chat assistant can guide you through sharing. For installation or host checks, use an assistant with access to the target machine. Keep passwords, enrollment keys, one-time codes, QR codes and private keys on your own devices.

| What you want | Prompt |
|---|---|
| Use an existing node with another app, device or family member | [Share an existing node](#share-an-existing-node) |
| Set up your first node on the default server | [A. Home node](#a-home-node-connectpalvenicom) |
| Connect a home node to your own control server | [B. Self-hosted setup](#b-home-node-your-own-control-server) |
| Run your own control server for accounts and relays | [C. Control server](#c-control-server) |
| Add a relay in another region | [D. Edge relay](#d-edge-relay) |

### Share an existing node

````text
Help me use an existing Palveni Connect home node with another app or family member.
See “One node for several apps” at https://github.com/chenqi92/palveni-connect.
Whenever I need to act on the website, in an app or at a terminal, tell me where to go and
what success looks like. Wait for me to confirm before continuing.

1. Ask which control server I use, who owns the node, the target app and device, which services
   to share and for how long. If I'm only receiving an invitation, start at step 4. If the app
   is already signed in as the owner, refresh and link the source without inviting myself.
   Check the control server address in the app. A NAS node with the default address still uses
   the default service. Both apps must use the same control server.
2. If you have host access, identify the existing installation and configuration. Check online
   status, lock and services with palveni-node status and palveni-node service list inside
   the existing container or on the node. Only add a missing service after I confirm its name,
   kind and host:port. Preserve the installation, enrollment, service IDs, control server, data
   volume and lock. If you lack host access, guide me through the node UI.
3. Check that /v1/info reports control server version 0.4.2 or newer and both apps have the
   required options. Updating only the home node is insufficient.
   On either server type, choose Connect My Other App or Device (ME-, 5 minutes) only for my
   own device if I want all current services on all nodes I own. Otherwise choose Share with
   Someone Else (SH-, 24 hours), one node, specific services and a duration. Reapproval replaces
   the old scope on that device and node. Check which services to keep.
   On older versions, use a website invitation. For the default service open My family at
   https://palveni.com/account?tab=connect. If delegation is needed, use Node Sharing >
   Link Website Account, Link app on the site, and confirm pairing on the original device.
   Use Share to pick services, recipient type and duration. A custom server uses its own site.
   If that interface is missing, refer me to the operator. Never ask for the owner's password
   or try to pair a custom server account with the official website.
4. Have the recipient sign in to the same server with their own account. On the default service
   they can turn on access without setting a password for the generated username. On a custom server
   these apps use an operator-issued username and password. Request a separate account if needed.
   In Node Sharing, scan or enter the prefixed code or enter the 16-character website invitation, then choose
   Request Access. One code per device. Skip Add Node. Owners already signed in can use services directly.
5. For an app code, have me match the six digits, account, app, device, services and expiry on both
   sides, choose Verify and Allow on the issuing device and personally complete system authentication.
   For website invitations, have the owner check the fingerprint and scope and approve unlocked nodes
   on the site. Cancel unknown, misdirected or mismatched requests. For either path on locked nodes,
   check palveni-node sharing list locally. Guide the owner to run
   palveni-node sharing approve <invitation-ID> --key <existing-local-lock-private-key-file>
   and type the fingerprint personally. Stop on an unknown lock state, missing key or mismatched
   fingerprint. Preserve the lock.
6. Have me refresh on the receiving device, verify access, add or link the source, sign in to
   the underlying service and test playback or reading from outside the LAN. Check file permissions
   in that service. Cancel misdirected codes. After a mistaken approval, revoke the device per node in
   the app and cancel pending requests. Website revocation affects every device on that share.
   Report completed checks and anything still unverified.

Never request or repeat passwords, tokens, private keys, codes, verification digits or QR images in chat.
Leave system authentication, pairing confirmation, invitation delivery and approvals to me.
````

### A. Home node (connect.palveni.com)

````text
Help me install a Palveni Connect home node on my Docker NAS or always-on Linux machine.
Repository https://github.com/chenqi92/palveni-connect, default server https://connect.palveni.com.

1. Check Docker and look for an existing node first. If installed, check its status and services,
   then follow “Share an existing node” in the README. Preserve its container, enrollment, volume
   and lock. Show me your plan and redacted configuration and wait for confirmation before changes.
2. For a new installation, ask for the node name, owner app account and each app's services,
   kinds and host:port reachable from the node. Examples include subsonic for Navidrome, http
   for Jellyfin and webdav for books. Only add services I request. Guide me to Palveni Connect
   in the owner's source list to turn on remote access or sign in. Enroll the node once.
3. Pin palveni/palveni-node to a specific release (0.4.1 or later) from the repository's Releases.
   Use deploy/node.toml and the node service in deploy/compose.yaml as references. Set
   control_url = "https://connect.palveni.com", data_dir = "/data", name and
   server_key = "80056095987ae92843531e29264996cd3f56d1da405c3369e61942b98930e87e".
   Keep automatic routing and the canonical address. Stop on a key mismatch. Write one
   [[service]] per service with id, name, kind and target.
4. Use host networking, a read-only root filesystem, cap_drop ALL, no-new-privileges, automatic
   restart, persistent /data and a read-only node.toml at /etc/palveni-node/node.toml.
   Leave the web page off by default. Open no public ports and leave the router alone.
   Before enabling a lock, check that the owner's devices have certificates and the owner can
   sign locally. Only public lock keys go in PALVENI_NODE_LOCK_KEYS.
5. Let me choose one enrollment method. For a code, guide me to run docker exec -it <container> paln
   locally after startup and press c on Account. I enter the code in Add Node in the owner's app
   within 10 minutes (first 8 characters on the same network, all 16 elsewhere). Alternatively,
   Add node under the intended account in My family on the site always takes the full 16.
   For a key, let me supply the owner's app-generated pck_ key locally as PALVENI_NODE_ENROLL_KEY
   on the first start only. Then remove the variable, recreate with the same volume and check
   the node ID is unchanged. Never request or show codes, passwords, tokens or private keys in chat.
6. Use docker exec <container> palveni-node status to check owner, online status, lock and services.
   Stop on an owner mismatch. Help me add or link a source and test it from outside the LAN.
   For other apps or family use “Share an existing node” in the README for each device. Leave
   approval on the issuing device or website and any locked node to me. Report verified
   results separately from steps still awaiting confirmation.
````

### B. Home node (your own control server)

````text
Help me configure a Palveni Connect home node on my Docker NAS or Linux host for my own server.
Use deploy/node.toml and deploy/compose.yaml at https://github.com/chenqi92/palveni-connect.

1. Check Docker and existing installations. Ask for my control server's HTTPS URL, version and
   signing public key from palveni-connect key. Compare it with serverKey at /v1/info. Stop on
   a mismatch or if the existing node uses another server. Preserve data and enrollment. For a
   matching node only check status, services and sharing. Show redacted changes for approval first.
2. For a new node ask for the owner, node name and service kinds and host:port for each app.
   Guide me to select the custom server and sign in on the owner's app. Pin palveni/palveni-node
   to the server's version. Website invitations require 0.4.1 or later for per-device approval.
   App codes also require control server 0.4.2 or later and two compatible apps.
3. In node.toml set control_url, server_key, data_dir = "/data", name and one [[service]] per
   approved service with id, name, kind and target. Use host networking, a read-only root,
   cap_drop ALL, no-new-privileges, automatic restart, persistent /data and a read-only config
   at /etc/palveni-node/node.toml. Leave the web page off by default. Open no public ports.
   Only set PALVENI_NODE_LOCK_KEYS if I request a lock and owner devices can use certificates.
   It takes public lock keys only.
4. Guide me to run docker exec -it <container> paln locally, press c on Account and enter the
   code in Add Node in the owner's app within 10 minutes (first 8 characters on the same network,
   all 16 elsewhere). Alternatively I can supply PALVENI_NODE_ENROLL_KEY locally from the app
   or palveni-connect-cli enroll-key for the first start only. Remove it after enrollment and
   recreate with the same volume. Never request or show codes, passwords, tokens or private keys.
5. Check owner, online status, lock and services with docker exec <container> palveni-node status.
   Use the same server in every app. The owner can link services directly. For other accounts,
   follow “Share an existing node” to choose a personal or restricted app code. Let the owner
   verify the request and authenticate on the issuing device. Older servers use the operator's
   own website for invitations, fingerprint checks and approval of unlocked nodes.
   Either path requires the owner to approve locked nodes locally with palveni-node sharing list,
   then palveni-node sharing approve <invitation-ID> --key <local-lock-private-key-file>
   and type the fingerprint personally. If neither path is available, explain what is missing.
   Don't use the official website, expose the internal API or substitute an account-wide share.
6. Walk me through choosing each service, signing in and testing from outside the LAN. Report
   changes, completed checks and remaining steps.
````

### C. Control server

````text
Please deploy the Palveni Connect control server on this Linux host with Docker Compose.
Use deploy/compose.yaml and deploy/connect.toml at https://github.com/chenqi92/palveni-connect.

1. Check existing installations, volumes, domain, DNS and reverse proxies. Ask for my certificate
   email, registration policy, data relay preference, per-connection rate and owner limits.
   Ask if I need the temporary web console, website integration or edge relays. Show me the plan
   and redacted files before changing files, DNS or firewall settings. Back up existing deployments
   first. Keep the original volume and signing key. Let me handle passwords, private keys, tokens
   and codes locally. Keep them out of chat and redact logs.
2. Check Docker and Compose. Pin palveni/palveni-connect to a specific version from Releases.
   Check what uses TCP 80, 443, 3340, 3341 and UDP 7842 and verify reachability. Publish TCP 3350
   and 3351 only for a data relay. Get a trusted TLS certificate. Make certs/fullchain.pem and
   certs/privkey.pem readable by UID 1000 and arrange a container restart on renewal.
3. Keep the read-only root, connect-data:/data and the connect service's /tmp tmpfs for SQLite
   temporary journals. In connect.toml set data_dir = "/data" and [api] bind = "0.0.0.0:7270"
   inside the container. Publish only to host loopback. Set [relay.tls] certificate paths and
   [relay.signal] public_url = "https://<domain>:3341". Add [relay.data] on 3351 if requested.
   Its default per connection is 50 Mbit/s, adjustable with bytes_per_second.
4. Reverse proxy HTTPS to 127.0.0.1:7270. Overwrite X-Forwarded-For at the outermost proxy,
   set [api] client_ip_header and list only verified trusted_proxies for multiple hops. Forward
   /generate_204 on port 80 to 127.0.0.1:3340. Keep admin and web false by default. Always exclude
   /admin and /v1/admin and their subpaths from public access. For the web console, enable both
   flags, use an SSH tunnel and open it temporarily with settings set --web-console 1h.
5. Only configure an identity provider and [internal] for my own site if requested. Publish on a
   private address, restrict sources and keep service tokens on the site backend. Family management
   needs website integration with /internal/v1/family. Owners approve locked nodes locally.
   Check all apps to keep before enabling per-app limits. app_channels only selects registration
   channels. The first app policy write restricts unlisted apps, so ask before writing.
6. Validate with docker compose config --quiet and run docker compose up -d connect. Prefix the
   following server commands with docker compose exec connect palveni-connect. On a new deployment,
   use user add --admin <name> and let me enter the password. Use a regular account for everyday
   access. Use console for administration or install deploy/palc. Registration defaults to closed.
   For invite-only registration keep it closed and use channel add and channel invite.
   Only run settings set --registration open if I request public sign-up.
7. If requested, enable the data relay with settings set --data-relay true and allow users with
   user set <name> --data-relay on or channel set <channel> --data-relay true. Check user quota
   <owner> first. Set --monthly-bytes <bytes> and --concurrent <grants> only as requested.
   All nodes, apps and guests share the owner's allowance. Direct data does not count.
8. Compare serverKey at https://<domain>/v1/info with the public key from the key command.
   Check the signal relay list and redacted logs. Explain how to back up connect-data, enroll
   a node and add an edge relay. Report what you verified and what remains untested.
````

### D. Edge relay

````text
Please add a regional Palveni Connect edge relay to my existing control server on this Docker
Linux host. Use deploy/compose.yaml and deploy/edge.toml at https://github.com/chenqi92/palveni-connect.

1. Check existing installations. Ask for the control server's HTTPS URL and version, edge name,
   region, domain, certificate email and whether to offer data relay at a specified rate.
   Show redacted settings for confirmation first. Never request, print or log tokens or private keys.
2. Match the palveni/palveni-connect image to the control server version. Check TCP 80, 3340, 3341
   and UDP 7842. Publish TCP 3350 and 3351 only for a data relay. Get a trusted TLS certificate
   readable by UID 1000 and restart the container on renewal.
3. In edge.toml set control_url, [relay.tls] and [relay.signal] public_url = "https://<domain>:3341".
   If requested set [relay.data] on 3351 and bytes_per_second (50 Mbit/s by default).
   If a proxy owns port 80, forward /generate_204 to 127.0.0.1:3340.
4. On first join only, have me run palveni-connect edge invite <name> --region <region> on the
   control server and supply the pcj_ token locally on the edge as PALVENI_EDGE_JOIN_TOKEN.
   Start the edge service with relay --edge-config /etc/palveni-connect/edge.toml. After joining,
   remove the variable and recreate the container with the same edge-data volume.
5. Check heartbeats in palc on the control server and relay addresses in /v1/info. With at least
   two available signal relays, home nodes using signaling can maintain a standby connection
   automatically. Keep one node and its original control URL. Data relaying still depends on
   the server switch, owner access and quotas. Report changes and distinguish online checks
   from actual failover tests.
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

[MIT](LICENSE).
