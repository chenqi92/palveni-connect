<div align="center">

# Palveni Connect

**从自己的 App 访问家里的服务：网络允许时直连，必要时才中转；账号、分享和中转都由你自己部署。**

[English](README.md) | 简体中文

</div>

<p align="center">
  <img src="assets/screenshots/console-overview-zh.svg" alt="终端管理界面：概览" width="49%">
  <img src="assets/screenshots/web-overview.png" alt="网页管理界面：概览" width="49%">
</p>

Palveni Connect 是一个可以自己部署的小型连接服务，只做一件事：让 [Primuse](https://github.com/chenqi92/primuse) 这类 App 在外面也能打开家里的 Navidrome、Jellyfin、SMB、WebDAV。不需要在路由器上开端口，服务运营方也看不到传输的内容。

- **点对点优先**：网络允许时，App 和家庭节点基于 QUIC（[iroh](https://github.com/n0-computer/iroh)）直接通信，中转只负责帮忙建立连接。
- **中转要花带宽，所以默认关闭**：限速的"信令中转"常开，只用于建立连接。全速的"数据中转"要运营方打开，并给注册渠道或账号开额度才能用。
- **凭邀请码注册**：默认不开放注册。管理员建好注册渠道，把渠道的邀请码发出去；每个渠道有自己的账号上限和数据中转策略，单个账号还能另行设置。
- **账号与按服务分享**：节点用节点上显示的代码或一次性密钥加入账号；分享到具体服务，可设到期；一个账号看不到、也连不上别人的节点。
- **多地区边缘中转**：新中转用一次性令牌加入；每个端点实测到所有中转的延迟，自动挂在最近的那个上。
- **服务端碰不到你的内容，也不知道你家在哪**：隧道端到端加密，控制端不保存家庭节点的任何网络地址。"节点锁"可以由 App 给每个新节点默认加上，加锁后节点只接受主人自己的密钥签过证书的设备，光有控制端也打不开节点。详见[服务端能看到什么](#服务端能看到什么)。
- **默认没有网页前端**：管理在服务器本机的终端界面里进行，每个中转的实时数据都能看到。网页管理界面也有，但配置文件允许之后，还要在终端界面里临时开放 1 或 4 小时才会出现。

## 目录

- [界面截图](#界面截图)
- [工作原理](#工作原理)
- [架构](#架构)
- [关联项目](#关联项目)
- [其他项目如何接入](#其他项目如何接入)
- [部署](#部署)
- [管理](#管理)
- [服务端能看到什么](#服务端能看到什么)
- [安全模型](#安全模型)
- [用 AI 助手安装](#用-ai-助手安装)
- [开发](#开发)

## 界面截图

| 终端管理界面（`palveni-connect console`） | 网页管理界面（默认关闭） |
|---|---|
| ![账号](assets/screenshots/console-accounts-zh.svg) | ![账号](assets/screenshots/web-accounts.png) |
| ![注册渠道](assets/screenshots/console-channels-zh.svg) | ![注册渠道](assets/screenshots/web-channels.png) |
| ![边缘中转](assets/screenshots/console-edges-zh.svg) | ![边缘中转](assets/screenshots/web-edges.png) |
| ![邀请边缘中转](assets/screenshots/console-invite-zh.svg) | ![登录](assets/screenshots/web-login.png) |
| ![设置：网页控制台已开放 1 小时](assets/screenshots/console-settings-zh.svg) | ![设置](assets/screenshots/web-settings.png) |

终端界面按系统语言显示（`LANG` 以 `zh` 开头时为中文，否则为英文）。网页截图为英文界面，网页端同样支持中文。

## 工作原理

```mermaid
sequenceDiagram
    autonumber
    participant App as 手机上的 App
    participant Control as 控制端
    participant Relay as 信令中转
    participant Node as 家庭节点（NAS）
    Node->>Control: 同步：我的"家"中转、我的服务
    Node->>Relay: 保持连接（它的"家"）
    App->>Control: 申请访问节点 N 的服务 S
    Control-->>App: 签名授权（10 分钟）+ 节点公钥和"家"中转
    App->>Relay: 经中转向节点 N 发起 QUIC 握手
    Relay->>Node: 转发密文
    App-->>Node: 在加密连接里互相告知地址
    App-->>Node: 双方同时向对方的地址发包
    Note over App,Node: QUIC 切到直连路径，中转退出
    App->>Node: 出示授权，之后每条 TCP 连接一条流
    Node->>Node: 离线验证授权，转发到 127.0.0.1:4533
```

1. 每个 App 安装、每个家庭节点都有自己的 Ed25519 密钥，公钥就是它在网络上的地址。
2. 家庭节点常驻连着自己的"家"中转，并告诉控制端是哪一个。节点从不上报自己的网络地址：控制端既不保存、也不下发你家在哪。
3. App 要连某个节点时，先向控制端要一张**授权**：控制端签名、10 分钟有效，写明节点、App 自己的公钥、可用的服务，以及是否允许经中转传数据。
4. App 先经中转连到节点，两端在这条端到端加密的连接里互相告知地址，然后同时向对方发包。两边的 NAT 都先看到了"出去"的流量，于是放行对方的回包。直连一建立，QUIC 立即切过去。
5. 节点用加入时固定下来的控制端公钥离线验证授权，并核对授权里写的正是 QUIC 握手刚刚证明过的那把客户端密钥；之后每条流只转发到它指定的服务，而且只能是配置文件里列出的服务。
6. 建立不了直连（例如两端都在严格的 NAT 后面）时，隧道留在中转上：走信令中转时节点拒绝传数据；节点主人有额度、走数据中转时全速。

## 架构

```mermaid
flowchart LR
    subgraph Cloud["你的服务器"]
        C["控制端<br/>账号、设备、分享、<br/>授权、中转目录"]
        S["信令中转<br/>限速"]
        D["数据中转<br/>全速，默认关"]
        E["边缘中转<br/>其他地区"]
        C --- S
        C --- D
        E -. "加入令牌、心跳、<br/>询问放行谁" .-> C
    end
    subgraph Home["家里的网络"]
        N["家庭节点<br/>palveni-node"]
        M["Navidrome / Jellyfin /<br/>SMB / WebDAV"]
        N --> M
    end
    A["App<br/>Primuse、Viozi、Lineby"]
    A -- "HTTPS：登录、授权" --> C
    N -- "HTTPS：同步、撤销" --> C
    A <== "QUIC 隧道，端到端加密<br/>直连或经中转" ==> N
```

| 组件 | 程序 / crate | 运行在 | 作用 |
|---|---|---|---|
| 控制端 | `palveni-connect serve` | 你的服务器 | 账号、设备、节点、分享、签发授权、中转目录；也可以自带信令和数据中转 |
| 边缘中转 | `palveni-connect relay` | 其他地区的服务器 | 只做中转，向控制端询问放行谁 |
| 家庭节点 | `palveni-node run` | NAS、家里的服务器、容器 | 验证授权，把流转发到配置里的本地服务 |
| 客户端库 | `palveni-connect-client` | App 内 | 登录、注册设备、开隧道、本地回环端口转发、续期授权、查看路径 |
| 协议 | `palveni-connect-proto` | 各处 | 身份、授权、设备证书、隧道帧、接口类型 |
| 管理界面 | `palveni-connect console`、`/admin` | 控制端服务器 | 终端界面（本机随时可用），网页界面（默认关闭） |

**两级中转**：

- 信令中转接受所有已注册的端点，每条连接默认限速 8 KiB/s，够建连、远不够传音视频。
- 数据中转只接受有额度的账号（账号自己的，或所在注册渠道给的）；节点主人有额度时，被分享的人访问这个节点也能用，用的是节点主人的额度。数据中转还要运营方打开开关才生效。
- 授权里带一个 `relay` 标记。没有这个标记时，节点只在直连建立后才转发数据。
- 有额度的节点只挂在数据中转上，并被挡在信令中转之外。

**边缘与选路**：

- 边缘中转用一次性令牌加入一次（`palveni-connect edge invite`），之后每 10 秒心跳一次。中转目录只列出已启用、并且最近有心跳的边缘。
- 端点实测到每个中转的延迟，挂在最近的那个上，并带迟滞避免来回切换。不在同一个地方的节点和手机会各自选离自己最近的中转，不需要按域名做就近解析。
- App 可以配同一个控制端的多个地址（例如不同网络上的入口）。客户端会同时请求，用最先回应、且服务端密钥一致的那个。

**账号与隔离**：

- 节点加入账号有两种方式：代码方式是节点显示 `KX7M-4QPD`，主人在已登录的 App 里输入，节点永远见不到密码；无界面的安装用一次性密钥。
- 注册设备和节点都要对一次性挑战签名。
- 分享到具体服务，可设到期。撤销分享、删除设备、停用账号都会产生撤销记录，节点在一次同步（15 秒）内收到并断开正在用的隧道。
- 无权访问和不存在一律返回 404。各类令牌前缀不同、分表保存、只存哈希。

## 关联项目

| 项目 | 是什么 | 如何使用 Palveni Connect |
|---|---|---|
| [Primuse](https://github.com/chenqi92/primuse) | iOS、macOS、Apple TV 音乐播放器，支持 NAS、媒体服务器、网盘、WebDAV 等音乐源 | 每个源多一种"远程访问方式"：经家庭节点访问家里的 Navidrome、Jellyfin、SMB、WebDAV |
| Viozi | 视频播放器（开发中） | 同样的远程访问方式，用于家里的视频库；最依赖直连和数据中转额度 |
| Lineby | 阅读 App（开发中） | 用同一个客户端库访问家里的书库服务 |
| Palveni Server | 自部署媒体服务器 | 密钥文件格式相同（`palveni-ed25519-secret-v1:`），但不要两边共用同一个密钥文件 |
| [iroh](https://github.com/n0-computer/iroh) | 支持直连、中转、多路径的 QUIC 传输库 | 底层传输；Palveni Connect 在它之上加了账号、授权、分享、两级中转和边缘 |

## 其他项目如何接入

媒体服务器的源地址不用改。Palveni Connect 只是多出来的一种访问方式，和"直连"、群晖 QuickConnect 这类厂商通道并列。

1. **配置**：在源编辑页的远程访问里加一项"Palveni Connect"，只保存节点 id 和服务 id（例如节点"家里 NAS"、服务 `navidrome`）。真实的目标地址留在节点上。
2. **运行时**：打开隧道，把服务转发到本机回环端口，再把现有客户端代码指向 `http://127.0.0.1:<端口>`。联网代码不用改别的。
3. **选路**：在家时仍然优先局域网地址，出门才走隧道。`Tunnel::path()` 能告诉你当前是直连还是中转，走中转时 App 可以降低码率。
4. **身份**：每个 App 安装生成一把密钥，放进钥匙串，每个账号注册一次（`ControlApi::register_device`）。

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
    // 同一个控制端的多个地址，用最先回应的那个。
    let urls = ["https://connect.example.com".to_owned()];
    let (api, info) = ControlApi::fastest(&urls, None).await?;
    api.login("alice", "correct horse battery").await?;
    let device = api.register_device(identity, "Alice 的 iPhone", Some("ios")).await?;

    let connector =
        Connector::bind(identity, api.clone(), &device.id, &info.relays, ConnectorOptions::default())
            .await?;
    let node = api.nodes().await?.into_iter().next().expect("一个节点");
    let tunnel = connector
        .open(&node.id, Some(ServiceScope::only(["navidrome"])))
        .await?;
    let forward = tunnel.forward("navidrome", "127.0.0.1:0".parse()?).await?;
    println!("Navidrome 在 http://{}", forward.local_addr());
    println!("路径：{:?}", tunnel.path().kind); // Direct（直连）或 Relay（中转）
    Ok(())
}
```

**Apple 平台**：

- [`apple/PalveniConnect`](apple/PalveniConnect) 是建在同一个 Rust 客户端上的 Swift 包（iOS 16、macOS 13、tvOS 16），绑定由 UniFFI 生成；XCFramework 用 `scripts/build-xcframework.sh` 在 Mac 上构建。
- `ConnectClient` 负责登录、设备、节点和分享。`ConnectClient.serve` 返回 `ServiceEndpoint`：每个节点和服务一个本机回环端口，进程存活期间不变，带 `warmUp()`、`path()` 和 `stop()`。
- `DeviceKeychain` 把设备密钥、会话和设备 id 存在只属于本机的钥匙串里；`signIn(…)` 和 `signUp(…, inviteCode:…)` 负责登录或注册、注册本机设备并把两者存好。`serverInfo().invites` 告诉 App 要不要显示邀请码输入框。
- 访问 HTTPS 服务时连本机回环端口，证书按服务自己的主机名校验。
- App 以远程包的方式引用，固定到某个发布版本；SwiftPM 会下载那个版本附带的 XCFramework：

  ```swift
  .package(url: "https://github.com/chenqi92/palveni-connect", exact: "0.2.0")
  ```

**节点锁**：上了锁的节点只接受带着主人锁密钥签发的证书的设备，所以 App 应当默认给每个节点上锁：

1. 为主人生成一次锁密钥（`lock::generate_lock_key`；Apple 平台用 `DeviceKeychain.lockKeyCreatingIfNeeded()`，存在 iCloud 钥匙串里，主人的所有设备都能拿到）。它永远不发给控制端。
2. 用它给主人的每台设备签证书（`lock::certify_device`、`signDeviceCertificate`，或 `ConnectClient.certifyThisDevice(with:label:)`），并用 `set_certificates` 带上。要把上锁的节点分享给别人，就给对方的设备公钥也签一张。
3. 新节点生来就上锁：App 生成加入密钥时，给出的部署命令里同时带上 `PALVENI_NODE_ENROLL_KEY` 和 `PALVENI_NODE_LOCK_KEYS=<锁公钥>`。用节点上显示的代码加入的节点，则在加入后 30 分钟内，接受主人设备经隧道设一次锁：`Connector::lock_node` / `ConnectClient.lockNode`。
4. `node_lock` 经隧道读取节点的锁状态（是否上锁、各锁密钥的指纹）；`change_node_lock` 用当前锁密钥签名，轮换、增加或删除锁密钥。

命令行对应：`palveni-connect-cli lock keygen`、`lock sign --key lock.key --device <设备公钥>`、`lock add <证书>`、`lock status <节点>`、`lock set <节点> --lock-key <公钥>`、`lock change <节点> --key lock.key --lock-key <公钥>`。

## 部署

每次发布都会推送 `linux/amd64` 与 `linux/arm64` 两种架构的镜像（见[发布](#发布)）：

| 镜像 | GHCR | Docker Hub |
|---|---|---|
| 控制端、边缘中转 | `ghcr.io/chenqi92/palveni-connect` | `palveni/palveni-connect` |
| 家庭节点 | `ghcr.io/chenqi92/palveni-node` | `palveni/palveni-node` |

自己构建：`docker build --target connect -t palveni-connect .`（家庭节点用 `--target node`）。

示例在 [`deploy/`](deploy)：`compose.yaml`、`connect.toml`、`edge.toml`、`node.toml`。

```sh
# 控制端（中转需要正式 TLS 证书，放在 deploy/certs）
docker compose -f deploy/compose.yaml up -d connect
docker compose -f deploy/compose.yaml exec connect palveni-connect user add --admin admin
docker compose -f deploy/compose.yaml exec connect palveni-connect console

# 其他地区的边缘中转（令牌来自 `palveni-connect edge invite east-1 --region east`）
PALVENI_EDGE_JOIN_TOKEN=pcj_... docker compose -f deploy/compose.yaml --profile edge up -d edge

# NAS 上的家庭节点（加入密钥在 App 里生成，或用 `palveni-connect-cli enroll-key`），
# 第一次启动就用主人的锁密钥上锁（App 会把两者一起给出）
PALVENI_NODE_ENROLL_KEY=pck_... PALVENI_NODE_LOCK_KEYS=<锁公钥> \
  docker compose -f deploy/compose.yaml --profile node up -d node
```

| 端口 | 协议 | 用途 |
|---|---|---|
| 7270 | TCP | 接口；只监听本机，前面放 TLS 反向代理 |
| 3340 / 3341 | TCP | 信令中转（HTTP / HTTPS） |
| 7842 | UDP | QUIC 地址探测（保持这个端口号） |
| 3350 / 3351 | TCP | 数据中转（打开之前不会被使用） |

家庭节点要用 `network_mode: host`：直连要用宿主机的 UDP，转发的目标通常也在局域网里。

客户端用中转主机 80 端口上的 `http://<中转主机>/generate_204` 检测网络门户。如果这台主机的 80 端口已经被反向代理占用，请把这一个路径转给中转的 HTTP 端口（3340），否则会误报网络门户。

中转的端口都可以在配置里改（中转地址里带着 HTTPS 端口），只有 7842/UDP 是客户端默认的，不要改。

## 管理

### 终端管理界面

终端界面在控制端服务器上运行，直接读数据库，不开任何端口，日常管理都在这里做：

```sh
palc                                             # palveni-connect console 的简写
palveni-connect console --lang zh                # 语言跟随 LANG；也可以 --lang zh 或 --lang en
docker exec -it <容器名> palc                    # 在容器里
```

服务端跑在 Docker 里时，在主机上装一次 [`deploy/palc`](deploy/palc)（`sudo install -m 755 deploy/palc /usr/local/bin/palc`）。之后在主机上直接输入 `palc`，它会找到控制端容器并打开管理界面；主机的 `LANG` 是中文时界面默认中文。

页面：概览、账号、渠道、节点、边缘中转、设置、审计。`Tab`、`←`、`→` 或 `1`–`7` 换页，`↑`、`↓` 选择，`L` 切换语言，`q` 退出；每页最下面一行列出这一页能做的操作（建渠道和邀请码、改中转模式、邀请边缘中转、改设置等）。

**实时数据**：概览页统计在线的家庭节点（90 秒内同步过）和活跃的客户端设备（15 分钟内取过授权），并列出每一个中转：本服务器的信令中转和数据中转，以及每个边缘中转；每个中转显示当前连接的客户端数、版本、最近一次心跳距今多久、已运行时长，边缘中转还显示它向本服务器发心跳的往返时间。边缘中转页按边缘逐个显示同样的数据和它的地址。运行中的服务每 10 秒记录一次自己的数据，边缘随每次心跳上报。这些都是按中转汇总的数字：不按账号或客户端收集任何数据，也不收集 App 的延迟。

**网页控制台的开放时段**：配置文件允许网页控制台时，可以在设置页把它开放 1 小时或 4 小时，或立即关闭（在这一行按 `enter`）。关闭期间 `/admin` 和管理接口一律返回 404，和没开启时完全一样；到点自动关闭。每次开放、关闭、到期都写进审计记录。配置文件没有允许时，设置页会说明要在 `connect.toml` 里改什么。

### 命令

```sh
palveni-connect console                          # 终端管理界面，在服务器上运行
palveni-connect user add --admin admin           # 密码在提示时输入，或用 PALVENI_CONNECT_PASSWORD
palveni-connect settings set --data-relay true   # 数据中转总开关，默认关
palveni-connect settings set --web-console 1h    # 网页控制台开放 1h 或 4h，或 off 立即关闭
palveni-connect user set alice --data-relay on   # on、off，或 inherit（跟随渠道）
palveni-connect channel add early-access --max-accounts 50
palveni-connect channel invite early-access --uses 10 --days 30
palveni-connect edge invite east-1 --region east # 生成边缘中转的一次性加入令牌
palveni-connect edge list
palveni-connect key                              # 节点固定的授权签名公钥
```

这些命令直接操作数据库，服务运行时也能用；运行中的服务在 15 秒内感知变化。

### 账号、注册渠道与邀请码

默认不开放注册，谁都不能自己建账号。账号有三个来源：

1. **管理员**：`user add`、两个管理界面，或管理接口。
2. **邀请码**：在 App 里用某个*注册渠道*的邀请码注册，账号归入这个渠道。
3. **身份服务**：`[[identity_provider]]` 打开 `allow_signup` 后，第一次用受信任服务的票据登录时自动建账号；再写上 `channel = "<渠道名>"`，这些账号就归入该渠道（见 [`deploy/connect.toml`](deploy/connect.toml)）。

`settings set --registration open` 开放注册后，谁都能注册；邀请码可填可不填，填了就进入对应渠道。

渠道替它名下的账号决定两件事：能不能再进新账号（注册开关、可选的账号上限、是否停用），以及能不能用数据中转：

```sh
palveni-connect channel add early-access --max-accounts 50 --note "First testers"
palveni-connect channel invite early-access --uses 10 --days 30   # 打印邀请码，只这一次
palveni-connect channel invites early-access     # 编号、已用次数、上限、到期和状态；不含邀请码本身
palveni-connect channel revoke ci_…              # 按编号作废
palveni-connect channel set early-access --data-relay true        # 渠道里「跟随渠道」的账号可用数据中转
palveni-connect channel set early-access --signup false           # 暂停新注册，已有账号不受影响
palveni-connect channel set early-access --disabled true          # 不再注册、不再给数据中转，账号照常用
palveni-connect channel set early-access --max-accounts none
palveni-connect user set dave --channel early-access              # 或 --channel none
palveni-connect channel list
```

**邀请码**形如 `7QK2-M9XD-4TPA`：12 位 Crockford base32（60 位随机数），在手机上也好输入；不区分大小写，空格和连字符可有可无，O、I、L 分别当作 0、1、1。邀请码只在生成时显示一次，服务器只保存它的 SHA-256 哈希。邀请码可用的条件是：没有作废、没有过期、还有剩余次数，且所在渠道启用、开着注册、没到账号上限。任何一条不满足，得到的回答都一样，别人无法借此探出邀请码的状态；具体原因只写进审计记录。注册请求在核对邀请码之前就计数限速（按来源地址，以及所有地址合计），次数的扣减和建账号在同一个事务里完成。App 读 `GET /v1/info` 里的 `invites`（有启用且开着注册的渠道时为 true）决定是否显示邀请码输入框，注册时把邀请码作为 `inviteCode` 随 `POST /v1/auth/register` 一起发送。

**按渠道、按账号控制数据中转**。总开关打开时，由每个账号的模式决定：

| 账号模式 | 能否用数据中转 |
|---|---|
| `inherit`（默认，跟随渠道） | 所在渠道给（渠道存在、启用、`--data-relay true`），或打开了「对所有账号开放」时可以 |
| `on` | 可以，不管渠道怎么设 |
| `off` | 不可以，不管渠道和「对所有账号开放」怎么设 |

渠道的变更和账号的变更生效方式相同：运行中的中转在 15 秒内重新核对（通过管理接口修改时立即核对），节点在下一次同步时搬到或离开数据中转，新签的授权按新结果。分享出去的节点仍然用节点主人的额度。旧数据库会原地迁移：原来有额度的账号变为 `on`，其余为 `inherit`。打开 `relay_from_ticket` 时，票据给了中转就把账号设为 `on`，没给就设回 `inherit`；管理员设为 `off` 的账号保持关闭。

打开 `[api] admin = true` 后，管理员也能通过 HTTP 做同样的事：`GET`/`POST /v1/admin/channels`、`PATCH /v1/admin/channels/{编号或名称}`、`GET`/`POST /v1/admin/channels/{编号或名称}/invites`、`DELETE /v1/admin/invites/{编号}`（作废），以及在 `PATCH /v1/admin/users/{id}` 里设置 `channel` 和 `dataRelayMode`。

网页管理界面默认关闭。要用时需同时打开两个开关，在服务器上临时开放一段时间，并通过 SSH 隧道访问，不要暴露在公网：

```toml
[api]
bind = "127.0.0.1:7270"
admin = true   # 远程管理接口
web = true     # /admin 网页管理界面，在服务器上开放期间可用
```

```sh
palveni-connect settings set --web-console 1h   # 或在终端界面的设置页里开放
ssh -L 7270:127.0.0.1:7270 你的服务器   # 然后打开 http://127.0.0.1:7270/admin
```

`web = true` 时，管理接口也跟着这个开放时段走：时段之外 `/v1/admin/*` 同样返回 404。只设 `admin = true`（不开网页控制台）时，管理接口按配置常开。

网页界面的安全措施：

- 静态页面直接编进程序，不从任何地方加载外部资源；
- 在严格的内容安全策略（CSP）下运行；
- 数据只按纯文本渲染；
- 登录令牌只保存在当前标签页（不用 Cookie）。

## 服务端能看到什么

Palveni Connect 的设计目标是：运营控制端的人（包括服务器主人自己），以及攻破控制端的人，都看不到、也碰不到用户的数据。

| 控制端保存的 | 控制端不保存的 |
|---|---|
| 用户名、密码哈希、注册渠道和邀请码（只存哈希） | 隧道里传的任何东西：隧道在 App 和节点之间端到端加密 |
| App 安装和家庭节点的设备名、平台和公钥 | Navidrome、SMB、WebDAV 等服务自己的密码 |
| 节点名称、节点上各服务的 id、名称和类型，以及节点挂在哪个中转上 | 服务在哪：`target` 地址只留在节点上的 `node.toml` 里 |
| 分享：谁能在什么期限内打开哪个节点的哪些服务 | 家庭节点的网络地址，公网的和家里局域网的都不存（旧版本存过，升级时会抹掉） |
| 审计记录、设备最近出现的时间，以及管理界面用的汇总数字 | 锁密钥和设备证书 |

和所有服务器一样，控制端和中转在连接存续期间能看到连接来自哪个地址。它们只在内存里拿来做限速，不保存；默认日志级别下，日志按公钥称呼设备和节点，从不记录 IP 地址。

**没有节点锁时**，授予访问权要信任控制端：节点接受的授权由它签发。掌握控制端的人（运营方或入侵者）可以给自己的设备签授权，打开任何没上锁的节点，能用到什么程度取决于那些服务自己的密码。他们仍然读不到别人的隧道。

**有了节点锁**，节点还要求设备持有只在主人手里的锁密钥签发的证书。控制端仍能不给、撤回访问权，但再也无法授予访问权。App 可以默认给每个节点上锁（见[节点锁](#其他项目如何接入)）：

- **加入时上锁**：App 给出的部署命令里，在加入密钥旁边带上锁公钥（`PALVENI_NODE_LOCK_KEYS`），节点第一次启动就是锁着的，整个过程控制端不参与；
- **首次使用时上锁**：用节点上显示的代码加入的节点，在加入后 30 分钟内，接受授权里注明是主人的设备经隧道设一次锁。这 30 分钟里要信任控制端说谁是主人；锁一旦设好，控制端签发的任何东西都改不了它；
- **之后**：只有当前锁密钥签名的请求，或在节点本机操作（`palveni-node lock set`；锁密钥丢失时用 `palveni-node lock reset`），才能改锁。

## 安全模型

每一层在出问题时能挡住什么：

1. **传输内容**：隧道是 App 与节点之间端到端加密的 QUIC，控制端和任何中转都读不到。
2. **家里服务的密码**：隧道只提供网络可达，Navidrome、SMB、WebDAV 仍然要各自登录。请保留这些密码。
3. **数据库泄露**：密码是 Argon2id 哈希，所有令牌和加入代码都只存哈希。
4. **签名密钥被盗**：拿到它的人能签授权，从而连到没上锁的节点（仍被第 2 层挡住）。开了**节点锁**的节点还要求设备证书，证书由只存在于主人设备上的锁密钥签发。这样控制端仍能撤销访问，但已经无法授予访问。端到端测试 `a_compromised_control_server_cannot_open_locked_nodes` 和 `a_forged_owner_grant_cannot_change_an_existing_lock` 用控制端真实的签名密钥签授权，验证了它既打不开上锁的节点，也改不了节点的锁。
5. **攻击面**：
   - 远程管理接口和网页界面默认关闭，管理通过 SSH 在终端界面里进行。允许网页界面时，也只能在服务器上临时开放一段时间。
   - 容器以非 root 用户、只读根文件系统、不带任何 capability 运行。
   - 登录、注册、邀请码、代码批准、设备注册都按账号和来源地址限速，邀请码还有全局限速，密码哈希的并发数有上限。
6. **应急处置**：
   1. 停掉控制端，删除 `server.key`（会自动生成新的）。
   2. 重新加入各个节点（它们固定的是旧密钥）。
   3. 让大家重新登录。授权最长 10 分钟有效，旧授权会自然过期。

节点锁的用法（App 通过 SDK 做的是同样的事）：

```sh
palveni-connect-cli lock keygen --out ~/palveni-lock.key        # 在你自己的电脑上
palveni-connect-cli lock sign --key ~/palveni-lock.key --device <设备公钥> --days 365

# 新节点，第一次启动就上锁
PALVENI_NODE_ENROLL_KEY=pck_... PALVENI_NODE_LOCK_KEYS=<锁公钥> palveni-node run
# 用代码加入的节点，在 30 分钟内由主人上锁
palveni-connect-cli lock set <节点 id> --lock-key <锁公钥>
# 用当前锁密钥签名，轮换、增加或删除锁密钥
palveni-connect-cli lock change <节点 id> --key ~/palveni-lock.key --lock-key <新公钥>

# 在节点本机
palveni-node lock status
palveni-node lock set <锁公钥>   # 本机操作随时有效
palveni-node lock reset          # 锁密钥丢了：解锁，30 分钟内主人的 App 可以重新上锁
```

节点把锁状态存在数据目录的 `lock.json` 里。`node.toml` 里的 `[lock] keys` 仍然有效，算作本机操作：这个列表一改，就替换节点当前的锁。

## 用 AI 助手安装

把下面的提示词复制给一个能在你服务器上执行命令的 AI 助手（例如通过 SSH 连接到服务器的助手）。它会先问清楚需要的信息，再动手。

````text
请帮我在这台装有 Docker 的 Linux 服务器上安装 Palveni Connect
（https://github.com/chenqi92/palveni-connect），这是一个自部署的连接服务。请遵守：
- 先问我：控制端使用的公网域名、申请 TLS 证书用的邮箱、这台服务器是否同时提供数据中转、
  之后是否还要部署边缘中转或家庭节点。不要自己猜。
- 不要把任何密钥信息（密码、pcs_/pcn_/pce_/pcj_/pck_ 开头的令牌、私钥）打印到对话里，
  也不要写进服务读取之外的文件；不要关闭 TLS 校验。
- 除非我明确要求，保持远程管理接口和网页界面关闭（[api] admin = false、web = false）；
  如果我要求打开，接口只监听 127.0.0.1，并通过 SSH 隧道访问。
- 写入每个文件前先给我看内容；执行会改动系统、防火墙或 DNS 的命令前先告诉我。

步骤：
1. 确认已安装 Docker 和 Docker Compose，并且 TCP 端口 80、443、3340、3341、3350、3351
   和 UDP 端口 7842 没有被占用。
2. 克隆仓库（或只下载 deploy/），参照 deploy/ 里的文件建立工作目录，包含 connect.toml、
   compose.yaml 和 certs/ 目录。
3. 为域名申请 TLS 证书（例如用 certbot），把 fullchain.pem 和 privkey.pem 放进 certs/，
   确保 UID 1000 可读；配置自动续期，并在续期后重启容器。
4. 填写 connect.toml：data_dir = "/data"；[api] bind = "0.0.0.0:7270"（只映射到宿主机的
   127.0.0.1）；[relay.tls] 证书路径；[relay.signal] public_url = "https://<域名>:3341"；
   只有我需要数据中转时才保留 [relay.data]（即使保留，也要之后手动打开才会生效）。
5. 在 127.0.0.1:7270 前面配置 TLS 反向代理（Caddy 或 nginx），对外地址为 https://<域名>，
   然后启动：docker compose up -d connect。
6. 用 docker compose exec connect palveni-connect user add --admin <用户名>
   创建第一个管理员，让我在提示时自己输入密码。
7. 验证：curl https://<域名>/v1/info 能返回服务端密钥和信令中转地址；
   docker compose logs connect 没有错误。用 docker compose exec connect palveni-connect key
   打印签名公钥，提醒我保存，供 node.toml 使用。
8. 告诉我如何打开终端管理界面（docker compose exec connect palveni-connect console）、
   以后如何打开数据中转、如何邀请边缘中转、如何用加入密钥接入家庭节点并用
   PALVENI_NODE_LOCK_KEYS 给它上锁。
最后汇报你改了什么、验证了什么，以及哪些没能完成。
````

## 开发

```sh
cargo test --workspace                       # 单元测试，以及本机上的端到端隧道测试
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

### 发布

发布由人手动触发：**Actions → Release → Run workflow**，填版本号，例如 `0.2.0`。

- 工作流先跑全部检查并构建所有产物：Apple 的 XCFramework 在 macOS 上构建，两个镜像分别在原生的 amd64 和 arm64 机器上编译。
- 全部成功后才提交版本号、打标签 `v<版本>`、建 GitHub Release（附 XCFramework）并给镜像打标签。构建失败不会留下标签、Release 或镜像标签。
- 勾选「只构建不发布」时只做检查和构建。

Docker Hub 需要在仓库里配置 Secret `DOCKERHUB_TOKEN`（有推送权限的访问令牌）；用户名默认 `palveni`，可以用仓库变量 `DOCKERHUB_USERNAME` 改。没有这个 Secret 时只推 GHCR。GHCR 上新建的镜像默认是私有的，第一次发布后要在镜像设置里改成公开。

`crates/connect-tests` 在一个进程里启动控制端、中转、家庭节点和客户端，经真实中转跑真实的 QUIC 隧道。覆盖的场景有：

- 账号隔离；
- 伪造和冒用授权；
- 分享范围与撤销；
- 两级中转及其开关；
- 边缘中转及其上报的数据；
- 节点锁（加入时配置、主人 App 设置、轮换、在节点本机重置）；
- 网页控制台的开放时段。

| crate | 内容 |
|---|---|
| `crates/connect-proto` | 身份、授权、设备证书、证明、隧道帧、接口类型 |
| `crates/connect-server` | 控制端、中转、边缘、管理界面、命令行 |
| `crates/connect-node` | 家庭节点 |
| `crates/connect-client` | 客户端库与 `palveni-connect-cli` |
| `crates/connect-tests` | 端到端测试 |

## 许可证

[MPL-2.0](LICENSE)。
