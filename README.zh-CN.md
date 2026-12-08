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
- **中转要花带宽，所以默认关闭**：限速的"信令中转"常开，只用于建立连接。带宽足够播放媒体的"数据中转"要运营方打开，并给注册渠道或账号开额度才能用；它对每条连接也限速（默认 50 Mbit/s），一个人占不满整台中转的上行带宽。
- **凭邀请码注册**：默认不开放注册。管理员建好注册渠道，把渠道的邀请码发出去；每个渠道有自己的账号上限和数据中转策略，单个账号还能另行设置。
- **账号与按服务分享**：节点用节点上显示的代码（短码只在节点所在的网络里有效）或一次性密钥加入账号；分享到具体服务，可设到期；一个账号看不到、也连不上别人的节点。
- **多地区边缘中转**：新中转用一次性令牌加入；每个端点实测到所有中转的延迟，自动挂在最近的那个上。
- **用自家网站的账号**：已经在运营方网站上有账号的人，直接用那个账号登录；网站通过只在内网应答的内部接口查找、列出、预先建好、修改、删除这些账号（尤其是数据中转权限）。详见[来自其他网站的账号](#来自其他网站的账号)。
- **服务端碰不到你的内容，也不知道你家在哪**：隧道端到端加密，控制端不保存家庭节点的任何网络地址。"节点锁"可以由 App 给每个新节点默认加上，加锁后节点只接受主人自己的密钥签过证书的设备，光有控制端也打不开节点。详见[服务端能看到什么](#服务端能看到什么)。
- **默认没有网页前端**：管理在服务器本机的终端界面里进行，每个中转的实时数据都能看到。网页管理界面也有，但配置文件允许之后，还要在终端界面里临时开放 1 或 4 小时才会出现。
- **看得见、管得了的家庭节点**：有群晖 DSM 和飞牛的安装包、给绿联等 NAS 的 Compose 模板、Linux 静态程序和 macOS 通用程序。每个节点都有终端界面 `paln`，还有可选的网页管理（只在本机和局域网能打开）；服务名随意起，中文也行，改了不用重启。详见[家庭节点](#家庭节点)。

## 目录

- [界面截图](#界面截图)
- [工作原理](#工作原理)
- [架构](#架构)
- [关联项目](#关联项目)
- [其他项目如何接入](#其他项目如何接入)
- [部署](#部署)
- [家庭节点](#家庭节点)
- [管理](#管理)
- [来自其他网站的账号](#来自其他网站的账号)
- [服务端能看到什么](#服务端能看到什么)
- [隔离](#隔离)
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
6. 建立不了直连（例如两端都在严格的 NAT 后面）时，隧道留在中转上：走信令中转时节点拒绝传数据；节点主人有额度、走数据中转时按中转对每条连接的限速跑（默认 50 Mbit/s），足够播放媒体。
7. App 不用节点时什么都不占着：隧道三分钟没有连接就关掉，最后一条隧道关掉一分钟后，设备的端点也关掉（不连中转、不发心跳）。下一次连接大约一秒内把两者重新建起来，本机端口不变。

## 架构

```mermaid
flowchart LR
    subgraph Cloud["你的服务器"]
        C["控制端<br/>账号、设备、分享、<br/>授权、中转目录"]
        S["信令中转<br/>限速"]
        D["数据中转<br/>够播媒体，默认关"]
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
| 家庭节点 | `palveni-node run` | NAS、家里的服务器、Mac、容器 | 验证授权，把流转发到它提供的本地服务；用 `paln` 和可选的网页管理 |
| 客户端库 | `palveni-connect-client` | App 内 | 登录、注册设备、开隧道、本地回环端口转发、续期授权、查看路径 |
| 协议 | `palveni-connect-proto` | 各处 | 身份、授权、设备证书、隧道帧、接口类型 |
| 管理界面 | `palveni-connect console`、`/admin` | 控制端服务器 | 终端界面（本机随时可用），网页界面（默认关闭） |

**两级中转**：

- 信令中转接受所有已注册的端点，每条连接默认限速 8 KiB/s，够建连、远不够传音视频。
- 数据中转只接受有额度的账号（账号自己的，或所在注册渠道给的）；节点主人有额度时，被分享的人访问这个节点也能用，用的是节点主人的额度。数据中转还要运营方打开开关才生效。
- 数据中转同样对每条连接限速，默认 50 Mbit/s（控制端和边缘中转都在 `[relay.data]` 里用 `bytes_per_second`、`burst_bytes` 调整，写 `"unlimited"` 则不限），几个用量大的人挤不掉其他人。
- 授权里带一个 `relay` 标记。没有这个标记时，节点只在直连建立后才转发数据。
- 有额度的节点只挂在数据中转上，并被挡在信令中转之外。

**边缘与选路**：

- 边缘中转用一次性令牌加入一次（`palveni-connect edge invite`），之后每 10 秒心跳一次。中转目录只列出已启用、并且最近有心跳的边缘。
- 端点实测到每个中转的延迟，挂在最近的那个上，并带迟滞避免来回切换。不在同一个地方的节点和手机会各自选离自己最近的中转，不需要按域名做就近解析。
- App 可以配同一个控制端的多个地址（例如不同网络上的入口）。客户端会同时请求，用最先回应、且服务端密钥一致的那个。

**账号与隔离**：

- 节点加入账号有两种方式：代码方式是节点显示 `KX7M-4QPD-9WTH-C3NB`，主人在已登录的 App 里输入，节点永远见不到密码；无界面的安装用一次性密钥。和节点在同一网络里输入前 8 位就够了；在别处要输入全部 16 位，所以猜中短码也不能从远处收走别人的节点（见[用代码加入](#用代码加入)）。
- 注册设备和节点都要对一次性挑战签名。
- 分享到具体服务，可设到期。撤销分享、删除设备、停用或注销账号都会产生撤销记录，节点在一次同步（15 秒）内收到并断开正在用的隧道。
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
- `DeviceKeychain` 把设备密钥、会话和设备 id 存在只属于本机的钥匙串里；`signIn(…)` 和 `signUp(…, inviteCode:…)` 负责登录或注册、注册本机设备并把两者存好；`deleteAccount(keychain:)` 在服务端注销账号，并像 `signOut(keychain:)` 一样把两者清掉（见[注销账号](#账号注册渠道与邀请码)）。`serverInfo().invites` 告诉 App 要不要显示邀请码输入框。
- 访问 HTTPS 服务时连本机回环端口，证书按服务自己的主机名校验。
- App 以远程包的方式引用，固定到某个发布版本；SwiftPM 会下载那个版本附带的 XCFramework：

  ```swift
  .package(url: "https://github.com/chenqi92/palveni-connect", exact: "0.2.1")
  ```

- tvOS 模拟器的切片只有 arm64：Rust 没有 x86_64 tvOS 模拟器的预编译标准库。tvOS App 的目标（以及挂在它上面的测试目标）要设 `EXCLUDED_ARCHS[sdk=appletvsimulator*] = x86_64`，否则面向通用 tvOS 模拟器的构建会链接失败。真机和 iOS 模拟器不受影响。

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
| 7271 | TCP | 给运营方自家系统用的内部接口：只在配置了 `[internal]` 时存在，只在内网（见[来自其他网站的账号](#来自其他网站的账号)） |

家庭节点要用 `network_mode: host`：直连要用宿主机的 UDP，转发的目标通常也在局域网里。

客户端用中转主机 80 端口上的 `http://<中转主机>/generate_204` 检测网络门户。如果这台主机的 80 端口已经被反向代理占用，请把这一个路径转给中转的 HTTP 端口（3340），否则会误报网络门户。

中转的端口都可以在配置里改（中转地址里带着 HTTPS 端口），只有 7842/UDP 是客户端默认的，不要改。

### 多个入口

同一个控制端可以有不止一个入口地址：例如某些网络里连不上主地址，就在另一处放一个反向代理转给它。入口背后是同一个控制端、同一把签名密钥，节点和 App 认的是这把密钥，所以换入口不影响身份。

- **App**：用 `ConnectClient.withAlternates`（Swift 里是 `ConnectClient.restore(controlURL:alternateURLs:keychain:)`）给出备用入口。主地址连不上时自动换下一个，之后先用能用的那个。只有连接都没建立时才换，所以请求不会重复发送；会话也会带到备用入口，所以只列同一个控制端的地址。
- **家庭节点**：`control_url` 写哪个入口都可以，`server_key` 不变。
- **多层代理**：每一层都要传递 `X-Forwarded-For`，最外面一层用真实客户端地址覆盖它（不要沿用客户端自己带来的值）；再在控制端 `[api]` 里把这些代理的地址列进 `trusted_proxies`，登录等限速才按真实客户端计算，节点短码也才按客户端真实所在的网络核对。

### 用代码加入

不带密钥运行 `palveni-node enroll`，节点会显示一串 16 位的代码，10 分钟内有效，然后等待批准：

```text
  On the same network as this node, the first 8 symbols are enough:
      KX7M-4QPD
  Anywhere else, enter the full code:
      KX7M-4QPD-9WTH-C3NB
```

- **和节点在同一网络里**，输入前 8 位就够了：手机和节点从同一个公网 IPv4 地址、或同一个 IPv6 /64 网段访问控制端。
- **在别处**，App 里要输入全部 16 位。完整代码只出现在节点自己的输出里，谁先输入谁就得到这个节点，所以不要给别人看。
- **不在节点身边时**，仍然推荐用加入密钥（`pck_…`，在 App 里或用 `palveni-connect-cli enroll-key` 生成）：不需要从节点上读代码，部署命令还能让节点从第一次启动就上锁。

大小写、空格、连字符都无所谓。在别的网络里输入短码，回答是 403 `different_network`（`ClientError::DifferentNetwork`，Swift 里是 `ConnectError.DifferentNetwork`）；代码不对或已过期是 404。已经用过的代码，同一个账号再输入（例如请求重试）会再返回那个节点，别的账号输入则回答 409 `code_used`（`ClientError::CodeUsed`、`ConnectError.CodeUsed`），说明已经有人抢先用过。节点会打印它加入的账号；如果不是你的，删掉数据目录里的 `node.key` 和 `node.json`，重新加入。每次尝试不论短码还是完整代码，都按同样的限速计数：按账号、按来源地址，以及所有账号合计。

同一个家里的设备，在控制端看来也可能不在同一网络：一台走 IPv4、另一台走 IPv6，手机用的是移动数据，控制端就在家里的局域网上（它看到的是每台设备各自的内网地址），或者显示代码之后控制端重启过。这些情况下输入完整代码都可以。控制端在反向代理后面时，要在 `[api]` 里设置 `client_ip_header`：否则所有客户端看起来都来自代理，短码在哪里都能用。

旧版节点会把收到的 16 位原样打印出来，输入全部 16 位在哪里都能用。旧版客户端把输入原样发出，`different_network` 会被当成普通的 403 拒绝（`Forbidden`），`code_used` 会被当成 409 服务端错误，都带着服务端的说明。

## 家庭节点

家庭节点 `palveni-node` 和它提供的服务放在一起：NAS、家里的服务器、Mac 或容器里都行。它只把隧道转发到你列出的服务，各服务自己的登录照旧。

<p align="center">
  <img src="assets/screenshots/paln-overview-zh.svg" alt="paln：概览" width="49%">
  <img src="assets/screenshots/node-web-overview.png" alt="节点网页管理：概览" width="49%">
</p>

| 装在哪 | 安装 | 怎么管理 |
|---|---|---|
| 群晖 DSM 7 | Release 里的 `PalveniNode-<架构>-<版本>.spk`，套件中心 › 手动安装 | 主菜单 › Palveni Node（局域网，密码在安装向导里设），SSH 里 `sudo paln` |
| 飞牛 fnOS | `palveninode_<版本>_<x86\|arm>.fpk`，应用中心 › 手动安装 | 桌面图标（飞牛登录，仅管理员），SSH 里 `sudo paln` |
| 绿联和其他装了 Docker 的 NAS | [`deploy/node-compose.yaml`](deploy/node-compose.yaml) | `http://<NAS>:7272`（设置码在容器日志里），`docker exec -it palveni-node paln` |
| Linux | `palveni-node-<版本>-linux-<架构>.tar.gz`（静态链接，各发行版通用） | `sudo paln`；打开时的网页 |
| macOS 13+ | `palveni-node-<版本>-macos-universal.tar.gz` | `paln`、`http://127.0.0.1:7272` |
| Android 8.0+（闲置手机 / 电视盒子） | `palveni-node-<版本>-android.apk` | 应用内图形界面（概览、服务、账号、日志、节点锁与后台保活中心） |
| 服务器上的 Docker | `palveni/palveni-node`，[`deploy/compose.yaml`](deploy/compose.yaml) | `docker compose exec node paln`，或在主机上装 [`deploy/paln`](deploy/paln) |

还没加入账号的节点会常驻等待（以前是直接退出）：`paln` 和网页上能显示在 App 里输入的代码，也能填一次性密钥（`pck_…`）。设了 `PALVENI_NODE_ENROLL_KEY` 的，和以前一样在第一次启动时加入。

### 群晖 DSM 7

1. 下载对应的 `.spk`：Intel、AMD 机型用 `x86_64`，64 位 ARM 机型（例如 RTD1296、RTD1619、Armada 37xx 系列）用 `armv8`。
2. **套件中心 › 手动安装**，选这个文件。套件没有群晖的签名，DSM 会提示发布者未知，继续即可。
3. 向导里填节点名称、控制端（用 `connect.palveni.com` 时保持默认）、可选的加入密钥和锁公钥，以及管理页面的密码。
4. 从主菜单打开 **Palveni Node**（只有管理员看得到），会在局域网里打开 `http://<NAS>:7272`。没填密钥的话在「账号」页加入，然后添加服务。

套件以自己的用户运行（`run-as: package`），从不用 root。数据在 `/var/packages/PalveniNode/var`，升级时保留；卸载时会问要不要保留。DSM 防火墙的应用列表里有「Palveni Node」（7272 端口）；这个端口不会出现在路由器端口转发的列表里。

### 飞牛 fnOS

1. 下载 `.fpk`：`x86` 或 `arm`。
2. **应用中心 › 手动安装**（左下角），选这个文件。暂未签名，飞牛会提示未经验证的应用，继续即可。
3. 向导里填节点名称、控制端，以及可选的加入密钥和锁公钥。
4. 从桌面打开 **Palveni Node**。它经飞牛自己的统一网关打开：飞牛先校验你的登录，节点只放行管理员。节点不另开端口。

### 绿联，以及任何装了 Docker 的 NAS

UGOS Pro 里：**Docker › 项目 › 创建**，粘贴 [`deploy/node-compose.yaml`](deploy/node-compose.yaml)（镜像版本号改成最新的 Release），部署。容器日志里有网页管理的一次性设置码；打开 `http://<NAS>:7272`，设好密码，加入账号，添加服务。终端里：`docker exec -it palveni-node paln`。群晖的 Container Manager 和其他 NAS 也能用这个文件。

### Linux

```sh
tar xzf palveni-node-<版本>-linux-x86_64.tar.gz && cd palveni-node-<版本>-linux-x86_64
sudo useradd --system --home /var/lib/palveni-node --shell /usr/sbin/nologin palveni-node
sudo install -m 755 palveni-node /usr/local/bin/ && sudo ln -sf palveni-node /usr/local/bin/paln
sudo install -d /etc/palveni-node && sudo install -m 644 node.toml /etc/palveni-node/   # 先改好
sudo install -m 644 palveni-node.service /etc/systemd/system/
sudo systemctl enable --now palveni-node
sudo paln
```

二进制是静态链接的（musl），不挑系统的 glibc 版本。systemd 单元让节点以自己的用户运行：系统只读、不带任何 capability、数据目录私有。

### macOS

```sh
tar xzf palveni-node-<版本>-macos-universal.tar.gz && cd palveni-node-<版本>-macos-universal
xattr -d com.apple.quarantine palveni-node      # 暂未公证：先去掉下载隔离属性
sudo install -m 755 palveni-node /usr/local/bin/ && sudo ln -sf palveni-node /usr/local/bin/paln
sudo palveni-node autostart enable              # 开机启动，以你的身份运行
paln
```

`autostart enable` 安装一个 launchd 守护进程（`/Library/LaunchDaemons/com.palveni.node.plist`），开机后不用登录就以你的身份运行节点。没有 node.toml 时，它在 `~/Library/Application Support/Palveni Node/` 下写一份，网页管理只在这台 Mac 上打开（`http://127.0.0.1:7272`），并打印设置码。用守护进程而不用 launch agent，是因为 macOS 允许 launchd 守护进程直接访问局域网，agent 却要本地网络权限。`--dry-run` 只显示要装的内容；`autostart disable` 卸掉。不想用 `xattr` 的话，也可以先运行一次，再到「系统设置 › 隐私与安全性」里允许。

### Android

没有服务器或 NAS 时，可以用一台插电连接家庭 Wi-Fi 的安卓手机或安卓电视盒子作为常驻家庭节点：

1. 从 Release 下载并安装 `palveni-node-<版本>-android.apk`（内置 `arm64-v8a` 与 `armeabi-v7a`）。
2. 在「设置」里选择默认的 `connect.palveni.com`，或切换到「自建控制端」填写自己的地址与签名公钥（支持一键拉取 `/v1/info` 公钥）。
3. 在「概览」启动节点，到「账号」显示代码（或粘贴 `pck_…` 一次性密钥）完成绑定，再到「服务」添加或一键探测局域网主机（NAS、路由器、电脑）上的服务。
4. 为避免息屏后被系统回收断联，请按「设置 › 后台保活中心」完成体检：允许常驻通知、忽略电池优化（Doze 白名单）、按厂商入口开启自启动与无限制省电、在最近任务锁定卡片，并保持默认的 CPU 唤醒锁、低延迟 Wi-Fi 锁与守护巡检开启；闲置专用机还可在保活中心按需开启「VPN 强保活模式（不接管流量）」（默认关闭，与 Clash/Tailscale 等其他 VPN 互斥；如在系统设置开启「始终开启的 VPN」，切勿勾选「阻止不使用 VPN 的连接」），或在「概览」启用暗屏值守模式。

### `paln`

`paln` 是节点的终端界面，风格和控制端的一样：状态（账号、是否在线、到各中转的往返时间、隧道数、节点锁），加入账号（大字显示代码，或输入密钥），服务（添加、改名、改目标、删除，探测本机的常见服务），日志，网页管理（临时开放 1 或 4 小时、生成设置码、清除密码）。语言跟随 `LANG`（以 `zh` 开头时为中文；`--lang en|zh`；按 `L` 切换）。

它通过数据目录里的套接字（`run/node.sock`）和运行中的节点通信，只有节点的用户和 root 能打开。节点没在运行时，它直接改节点的文件。

| | `paln` 是 |
|---|---|
| 直接安装 | 指向 `palveni-node` 的链接，等于 `palveni-node console` |
| Docker 镜像里 | `docker exec -it <容器> paln` |
| Docker 主机上 | [`deploy/paln`](deploy/paln)：找到节点的容器，在里面打开界面 |
| 群晖、飞牛 | `sudo paln`（节点的文件属于套件自己的用户） |

<p align="center">
  <img src="assets/screenshots/paln-join-zh.svg" alt="paln：用代码加入" width="49%">
  <img src="assets/screenshots/paln-services-zh.svg" alt="paln：服务" width="49%">
</p>

### 服务管理

```sh
palveni-node service add 家里的音乐 --target 127.0.0.1:4533        # 名称随意，中文也行
palveni-node service add 照片 --target 192.168.1.10:445 --kind smb
palveni-node service rename subsonic 客厅的音乐                   # 按 id 或名称
palveni-node service set smb --target 192.168.1.11:445
palveni-node service remove smb
palveni-node service list
palveni-node service probe                                        # 本机的常见服务
```

- 用命令、`paln` 或网页加的服务存在数据目录的 `services.json` 里。`node.toml` 里手写的服务保持原样：命令不改 node.toml（Docker 里它是只读挂载的），和它同 id 或同名的服务以 node.toml 为准。
- 运行中的节点立即生效（直接改文件的几秒内生效），并马上告诉控制端；主人的 App 和被分享的人下次列出节点时就能看到新名字。正在连被删除或改了目标的服务的连接会断开。
- id 从名字里的字母数字生成；中文名用类型做 id（`subsonic`、`smb-2`）。分享和 App 里的设置认 id，所以改名不影响；删掉的服务的 id 不会自动给新服务用，分享不会悄悄覆盖到别的服务上。
- 探测只看本机（回环地址和本机自己的地址）上的少数端口（Navidrome、Subsonic、Jellyfin、Emby、Plex、SMB、WebDAV、Audiobookshelf、Komga、calibre-web），只在你要求时探测，不扫描网络里的其他设备。

### 网页管理

| | 默认 |
|---|---|
| 命令行的 `palveni-node`、Docker | 关闭；`palveni-node web open 1h`（或 `4h`）临时开放，node.toml 里 `[web] enabled = true` 长期开 |
| 群晖套件 | 开，局域网，7272 端口，密码在向导里设 |
| 飞牛应用 | 只经飞牛网关打开（飞牛登录，仅管理员） |
| 绿联 compose 模板 | 开，局域网，7272 端口，设置码在容器日志里 |
| macOS `autostart enable` | 开，只在这台 Mac 上（`127.0.0.1:7272`） |

```toml
[web]
enabled = true
listen = ["lan"]           # 本机所有地址，局域网以外来的连接直接断开；
                           # 或者写具体地址，例如 "127.0.0.1:7272"（只能是回环或局域网地址）
hosts = ["nas.home.arpa"]  # 除了 IP、localhost 和 *.local，用来打开它的名字
```

- **只在本机和局域网。** 只监听回环或局域网地址（`listen` 里写公网地址会报错）；来自其他源地址的连接（例如公网 IPv6）在读到任何内容前就断开。隧道和中转都到不了它：隧道只连列出的服务，指向本机管理端口的服务会被拒绝。
- **第一次打开**：先输入一次性设置码（10 位，24 小时内有效：`paln` › 网页，`palveni-node web setup-code`，或启动时容器日志里那一行），再设至少 10 个字符的密码（Argon2id）。之后登录用会话令牌，存在标签页里（勾选「保持登录」则一周），不用 Cookie。每个地址 15 分钟内最多试 5 次，所有地址合计 20 次。会改东西的请求必须来自这个页面本身，`Host` 必须是 IP、`localhost`、`.local` 名字或 `hosts` 里列的名字（防 DNS 重绑定）。
- **它做不了的**：改节点锁、退出账号、开关它自己。这些只能在本机做（`paln`、`palveni-node lock|web`）。
- **经 NAS 网关**（飞牛）：不开 TCP 端口；系统先校验自己的登录，节点只放行管理员。

<p align="center">
  <img src="assets/screenshots/node-web-services.png" alt="网页管理：服务" width="49%">
  <img src="assets/screenshots/node-web-join.png" alt="网页管理：用代码加入" width="49%">
</p>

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
palveni-connect internal-token create palveni-site   # 内部接口的服务令牌，只打印这一次
palveni-connect internal-token list              # 编号、标签、最近使用、状态；不含令牌本身
palveni-connect internal-token revoke palveni-site   # 按标签或编号作废，立即失效
palveni-connect key                              # 节点固定的授权签名公钥
```

这些命令直接操作数据库，服务运行时也能用；运行中的服务在 15 秒内感知变化。

### 账号、注册渠道与邀请码

默认不开放注册，谁都不能自己建账号。账号有三个来源：

1. **管理员**：`user add`、两个管理界面，或管理接口。
2. **邀请码**：在 App 里用某个*注册渠道*的邀请码注册，账号归入这个渠道。
3. **身份服务**：`[[identity_provider]]` 打开 `allow_signup` 后，第一次用受信任服务的票据登录时自动建账号；再写上 `channel = "<渠道名>"`，这些账号就归入该渠道；写上 `app_channels`，各个 App 的账号归入各自的渠道（见[来自其他网站的账号](#来自其他网站的账号)和 [`deploy/connect.toml`](deploy/connect.toml)）。

`settings set --registration open` 开放注册后，谁都能注册；邀请码可填可不填，填了就进入对应渠道。

**注销账号**：不管账号从哪来，本人都能在 App 里注销。带会话调用 `DELETE /v1/me`（`ControlApi::delete_account`；Apple 平台用 `ConnectClient.deleteAccount(keychain:)`），返回 204，并在同一个事务里删掉账号本身和它的会话、App 设备、家庭节点、这些节点的分享和它收到的分享、与身份服务的关联，以及未完成的加入流程、一次性加入密钥和挑战。访问权的结束方式和逐台删除设备一样：中转立刻断开它的设备和节点，别人的节点在下一次同步时断开它的设备，它自己的节点在下一次同步时停止服务。之后同一个身份在允许注册的身份服务下登录，会得到一个全新的空账号。审计日志记一条 `user.delete`；审计记录只用 id 指代账号，到期后自然清除。没有有效会话时返回 401；最后一个未停用的管理员会被拒绝（409），先把另一个账号设为管理员才行。运营方网站删掉某个人时，通过[内部接口](#来自其他网站的账号)删掉这个人的账号。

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

渠道的变更和账号的变更生效方式相同：运行中的中转在 15 秒内重新核对（通过管理接口修改时立即核对），节点在下一次同步时搬到或离开数据中转，新签的授权按新结果。分享出去的节点仍然用节点主人的额度。旧数据库会原地迁移：原来有额度的账号变为 `on`，其余为 `inherit`。设了 `relay_from_ticket = true` 时，票据给了中转就把账号设为 `on`，没给就设回 `inherit`；管理员设为 `off` 的账号保持关闭。默认不打开，此时票据从不改动中转模式（推荐这样用，见[来自其他网站的账号](#来自其他网站的账号)）。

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

## 来自其他网站的账号

运营方自己还有一个带账号体系的网站时，网站的用户可以直接用那边的账号使用 Palveni Connect，网站也能管理他们的权限。由四部分配合完成：

1. **网站作为身份服务**：网站用 Ed25519 密钥签发短时效的登录票据（紧凑 JWS，`alg: EdDSA`，最长 15 分钟，只能用一次）；控制端只持有公钥，写在 `[[identity_provider]]` 里。App 把票据交给 `POST /v1/auth/exchange`。第一次登录时自动建账号，用户名为 `<身份服务 id>-<SHA-256(subject) 的前 10 位十六进制>`（被占用时依次加 `-1`、`-2`…），没有密码。
2. **给这些账号一个渠道**：写上 `channel = "site"`，这些账号归入该注册渠道，渠道的账号上限和数据中转策略对它们生效；暂停渠道注册后不再建新账号，已有账号照常登录。一个身份服务给多个 App 签票据时，可以用 `app_channels` 按票据里的 `app` 声明给每个 App 指定自己的渠道：新账号归入它第一张票据所写 App 的渠道。票据没有 `app`、或者 App 不在表里时用 `channel`（没写 `channel` 就不归入任何渠道），不会因此被拒。只对新账号生效：已有账号留在原来的渠道，之后用哪个 App 登录都不变。通过内部接口预先建账号时不带 App，用 `channel`。
3. **票据不带中转权限**：`relay_from_ticket = false`（默认）时，票据从不改动账号的数据中转模式。推荐这样配置：中转权限只通过内部接口修改，这样即使票据签名密钥泄露，也只能建账号、让人登录，永远开不了数据中转。（打开了内部接口、又有身份服务设着 `relay_from_ticket = true` 时，服务启动会给出警告。）
4. **内部接口**：网站通过它查找、列出、预先建好、修改、删除这些账号，读取各中转的实时数据，只在内网可用。

```toml
[[identity_provider]]
id = "palveni-site"
public_key = "<64 个十六进制字符>"
allow_signup = true
relay_from_ticket = false   # 票据从不改动数据中转模式
channel = "site"            # 先建好：palveni-connect channel add site
# 一个身份服务给多个 App 签票据时：各 App 的新账号归入各自的渠道（都要先建好），
# 不在表里的 App 用 `channel`。
# app_channels = { primuse = "primuse", viozi = "viozi" }

[internal]
bind = "10.0.0.57:7271"     # 控制端在内网上的地址
allow = ["10.0.0.0/24"]     # 允许连进来的地址范围，只能是内网范围
```

```sh
palveni-connect channel add site
palveni-connect internal-token create palveni-site   # 只打印这一次：交给网站保存
```

在 Docker 里，容器内监听 `0.0.0.0:7271`，端口只映射到内网地址（`compose.yaml` 里写 `"10.0.0.57:7271:7271"`）。Docker 常规的端口映射会保留来访地址；如果网站仍被允许列表挡住，用 `RUST_LOG=palveni_connect_server=debug` 运行，日志会给出每个被拒连接在服务端看来的地址。

**内部接口的防护**：

- 没有 `[internal]` 段就不存在。它有自己的监听端口，公开接口从不响应它的路径。
- TCP 连接的对端地址必须落在 `allow` 里，而 `allow` 只接受内网、共享地址（100.64.0.0/10）、本机回环和链路本地范围；`bind` 也必须是这样的地址（容器内可以是全部地址）。从不看 `X-Forwarded-For` 这类转发头，所以不要在它前面放代理。其他地址来的连接在读到任何数据之前就被重置。
- 每个请求都要带服务令牌（`Authorization: Bearer pci_…`）：在服务器上用 `internal-token create` 生成，只存 SHA-256 哈希，用 `internal-token revoke` 作废后立即失效。会话、节点、边缘的令牌在这里都不能用，服务令牌在别处也不能用。
- 限制：请求体最多 16 KiB，每个请求最多 10 秒，同时最多 64 个请求，每个令牌每分钟最多 600 个请求；一个地址出示 30 次错误令牌后会被拒绝，直到第一次出错满 10 分钟。只收发 JSON；没有 CORS，浏览器标记过的请求（带 `Origin`、`Sec-Fetch-Mode`）一律拒绝。
- 每一次修改都写进审计记录，操作者记为 `internal:<令牌标签>`；请求带了 `X-Palveni-Actor: <编号>`（网站自己给操作人的编号）时，后面再加 `/<编号>`。编号只保留 ASCII 字母、数字和 `._-@:+`，最多 64 个字符，其他字符换成 `_`。
- 只能操作关联了本服务器所配身份服务的身份的账号（别的账号一律返回 404，和不存在的账号一样）：只能改数据中转模式和是否停用，以及解除身份关联、删除账号。管理员账号（返回 403）、注册开关、网页控制台仍然只能在服务器上管理。

**接口**：`{provider}` 是 `[[identity_provider]]` 的 id；`{subject}` 是网站对这个人的编号（即票据里的 `sub`，按 URL 编码）；`{id}` 是账号编号（`u_…`）。

| 请求 | 作用 |
|---|---|
| `GET /internal/v1/identities/{provider}/{subject}` | 返回账号，没有则 404 |
| `PUT /internal/v1/identities/{provider}/{subject}` | 在本人第一次登录之前建好账号，和那次登录建出来的完全一样（201）；已有则原样返回（200） |
| `PATCH /internal/v1/identities/{provider}/{subject}` | 修改 `dataRelayMode`（`on`、`off` 或 `inherit`）和 `disabled`，可只改其一 |
| `DELETE /internal/v1/identities/{provider}/{subject}` | 网站删掉了这个人时调用：这个身份是账号唯一的登录方式（没有密码、没有关联别的身份）时，像 `DELETE /v1/me` 一样删掉整个账号，停用的也删；否则只解除这个身份的关联。返回 200 和 `{"provider", "subject", "userId", "removed": "account"}` 或 `"removed": "link"`；这个身份没有账号时（包括重复请求）返回 404 |
| `GET /internal/v1/accounts` | 关联了所配身份服务的账号，新建的在前，分页返回：`channel`（渠道名）、`q`（用户名的一部分、账号编号或某个身份的 subject）、`limit`（1-200，默认 50）、`cursor`（上一页的 `nextCursor`）；返回 `{"items": [...], "nextCursor": "…" 或 null}` |
| `GET /internal/v1/accounts/{id}` | 返回列表里的那一项，没有则 404 |
| `PATCH /internal/v1/accounts/{id}` | 同身份的 `PATCH`：`dataRelayMode` 和 `disabled`；返回列表里的那一项 |
| `DELETE /internal/v1/accounts/{id}` | 像 `DELETE /v1/me` 一样删掉整个账号，不管它还有没有别的登录方式，停用的也删；返回 200 和 `{"id", "username", "removed": "account"}`；没有这个账号时（包括重复请求）返回 404 |
| `GET /internal/v1/stats` | 概览页的数据：账号、节点、设备，以及每个中转的客户端数、心跳间隔、运行时长、往返时间和版本 |
| `GET`、`PATCH /internal/v1/settings` | `dataRelayEnabled`，即数据中转的总开关 |

返回的账号包括用户编号、用户名、渠道、数据中转模式与实际是否可用、是否停用和时间，名下的 App 设备（名称、平台、最近出现）和节点（名称、是否在线、最近出现、服务），不含任何地址、令牌或密钥。账号列表里每一项有 `id`、`username`、`channel`、`createdAt`、`lastSeenAt`（最近一次连接、节点同步或登录的时间，从没有过为 `null`）、App 设备数 `devices` 和节点数 `nodes`、`dataRelayMode`、`dataRelayEffective`、`disabled`、`isAdmin`，以及它在所配身份服务下的身份 `identities`（`provider`、`subject`）。修改的生效方式和管理界面一样：运行中的中转立即重新核对连接，节点在下一次同步时搬到或离开数据中转，新签的授权按新结果。`relay_from_ticket = false` 的身份服务签发的票据，不会改动在这里设的模式。

```sh
curl -sS -X PATCH http://10.0.0.57:7271/internal/v1/identities/palveni-site/42 \
  -H "Authorization: Bearer $PALVENI_INTERNAL_TOKEN" -H "X-Palveni-Actor: admin-7" \
  -H "Content-Type: application/json" -d '{"dataRelayMode":"on"}'
```

## 服务端能看到什么

Palveni Connect 的设计目标是：运营控制端的人（包括服务器主人自己），以及攻破控制端的人，都看不到、也碰不到用户的数据。

| 控制端保存的 | 控制端不保存的 |
|---|---|
| 用户名、密码哈希、注册渠道和邀请码（只存哈希） | 隧道里传的任何东西：隧道在 App 和节点之间端到端加密 |
| App 安装和家庭节点的设备名、平台和公钥 | Navidrome、SMB、WebDAV 等服务自己的密码 |
| 节点名称、节点上各服务的 id、名称和类型，以及节点挂在哪个中转上 | 服务在哪：`target` 地址只留在节点上的 `node.toml` 里 |
| 分享：谁能在什么期限内打开哪个节点的哪些服务 | 家庭节点的网络地址，公网的和家里局域网的都不存（旧版本存过，升级时会抹掉） |
| 审计记录、设备最近出现的时间，以及管理界面用的汇总数字 | 锁密钥和设备证书 |

和所有服务器一样，控制端和中转在连接存续期间能看到连接来自哪个地址。它们只在内存里拿来做限速，不保存；默认日志级别下，日志按公钥称呼设备和节点，从不记录 IP 地址。唯一的例外也不保存地址：节点的代码等待批准期间（最多 10 分钟），数据库里存着节点所在网络的哈希，用来核对短码是在哪里输入的；哈希的密钥只在控制端进程的内存里，代码批准后这条哈希就删掉。

**没有节点锁时**，授予访问权要信任控制端：节点接受的授权由它签发。掌握控制端的人（运营方或入侵者）可以给自己的设备签授权，打开任何没上锁的节点，能用到什么程度取决于那些服务自己的密码。他们仍然读不到别人的隧道。

**有了节点锁**，节点还要求设备持有只在主人手里的锁密钥签发的证书。控制端仍能不给、撤回访问权，但再也无法授予访问权。App 可以默认给每个节点上锁（见[节点锁](#其他项目如何接入)）：

- **加入时上锁**：App 给出的部署命令里，在加入密钥旁边带上锁公钥（`PALVENI_NODE_LOCK_KEYS`），节点第一次启动就是锁着的，整个过程控制端不参与；
- **首次使用时上锁**：用节点上显示的代码加入的节点，在加入后 30 分钟内，接受授权里注明是主人的设备经隧道设一次锁。这 30 分钟里要信任控制端说谁是主人；锁一旦设好，控制端签发的任何东西都改不了它；
- **之后**：只有当前锁密钥签名的请求，或在节点本机操作（`palveni-node lock set`；锁密钥丢失时用 `palveni-node lock reset`），才能改锁。

## 隔离

很多人共用同一个控制端和同一批中转，但谁也碰不到别人的流量和节点：

- **中转只转发端到端加密的数据包**：隧道是 App 和节点之间的 QUIC，中转看到的只是发给某个端点公钥的密文，手里也没有任何能解开它的密钥。
- **端点用自己的密钥向中转证明身份**：每条连到中转的连接，一开始都要证明自己持有所声称的密钥。中转只把发给某把公钥的包交给证明过这把公钥的连接，并给连接发出的每个包标上这条连接自己的公钥；所以谁也收不到别人的流量，也冒充不了别人发包，硬塞进隧道的东西过不了加密校验。
- **账号之间看不到彼此的节点**：节点只属于一个账号，别的账号只能通过分享访问：只限分享的服务，只到分享结束为止。无权访问的节点和不存在的节点都返回 404。
- **节点锁连运营方也挡在外面**：上了锁的节点还要求设备证书，证书由主人的锁密钥签发，这把密钥从不经过服务器（见[服务端能看到什么](#服务端能看到什么)）。
- **数据中转最好放在单独的边缘主机上**：边缘主机上没有数据库，也没有签名密钥，只有它自己的令牌，放行谁要问控制端；丢了一台边缘主机，既泄露不了账号，也拿不到授予访问的能力。
- **按连接限速，一个人挤不掉别人**：信令中转每条连接 8 KiB/s，数据中转默认 50 Mbit/s；中转对每个端点只保留最新的一条连接，开多条连接也不会放大额度。

## 安全模型

每一层在出问题时能挡住什么：

1. **传输内容**：隧道是 App 与节点之间端到端加密的 QUIC，控制端和任何中转都读不到。
2. **家里服务的密码**：隧道只提供网络可达，Navidrome、SMB、WebDAV 仍然要各自登录。请保留这些密码。
3. **数据库泄露**：密码是 Argon2id 哈希，所有令牌和加入代码都只存哈希。节点短码位数少，能从哈希反推出来，但它只在节点所在的网络里有效，而数据库看不出是哪个网络；完整代码（80 位）反推不出来。
4. **签名密钥被盗**：拿到它的人能签授权，从而连到没上锁的节点（仍被第 2 层挡住）。开了**节点锁**的节点还要求设备证书，证书由只存在于主人设备上的锁密钥签发。这样控制端仍能撤销访问，但已经无法授予访问。端到端测试 `a_compromised_control_server_cannot_open_locked_nodes` 和 `a_forged_owner_grant_cannot_change_an_existing_lock` 用控制端真实的签名密钥签授权，验证了它既打不开上锁的节点，也改不了节点的锁。
5. **攻击面**：
   - 远程管理接口和网页界面默认关闭，管理通过 SSH 在终端界面里进行。允许网页界面时，也只能在服务器上临时开放一段时间。
   - 内部接口只在配置了 `[internal]` 时存在，只在内网监听，只接受允许列表里的来源地址和服务令牌。
   - 容器以非 root 用户、只读根文件系统、不带任何 capability 运行。
   - 登录、注册、邀请码、代码批准、设备注册都按账号和来源地址限速，邀请码还有全局限速，密码哈希的并发数有上限。
   - 节点短码只在节点所在的网络里有效（见[用代码加入](#用代码加入)）。
   - 家庭节点的网页管理默认关闭（NAS 安装包里默认打开），只在本机和局域网能打开，先要设置码再要密码，改不了节点锁；经飞牛网关打开时用飞牛自己的登录，只有管理员能进。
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

按你的情况选一套提示词，复制给一个能在那台机器上执行命令的 AI 助手（例如通过 SSH 连上去的助手）。每套提示词都让它先问清楚需要的信息，再动手。

| 你的情况 | 用哪一套 |
|---|---|
| 只想让 App 在外面也能连到家里的服务，使用我们运营的控制端 `connect.palveni.com` | A. 家庭节点（使用 connect.palveni.com） |
| 家庭节点连到你自己部署的控制端 | B. 家庭节点（使用自建控制端） |
| 自己部署控制端：账号、信令中转，可选数据中转和网页控制台 | C. 控制端 |
| 给已有的控制端加一个地区的中转 | D. 边缘中转 |

先分清两件事：

- **家庭节点只做转发**。它不需要公网 IP，也不开放入站端口（除非你愿意在路由器上给它做一个 UDP 端口转发，让直连更容易成功）。节点上没有数据中转和网页控制台：能不能经中转传数据，由控制端按账号决定。
- **数据中转和网页控制台属于控制端和边缘中转**，默认都是关的。数据中转最适合放在边缘中转上；网页控制台只在需要时临时开放，并且只经 SSH 隧道访问。

使用 `connect.palveni.com` 时，先在 App 里登录（例如「用 Primuse AI 登录」），再装节点。

### A. 家庭节点（使用 connect.palveni.com）

````text
请帮我在这台装有 Docker 的 NAS（或家里一直开着的 Linux 机器）上安装 Palveni Connect 的家庭节点
（https://github.com/chenqi92/palveni-connect），连接到控制端 https://connect.palveni.com。请遵守：
- 先问我，不要自己猜：
  1. 要让 App 访问哪些服务、各自的地址和类型（例如 Navidrome 在 127.0.0.1:4533 是 http，
     SMB 在 192.168.1.10:445 是 smb，Jellyfin 在 127.0.0.1:8096 是 http；类型可选 http、https、
     smb、webdav、subsonic、tcp）；
  2. 节点叫什么名字；
  3. 用哪种方式加入：App 里「设置 › Palveni Connect › 添加节点 › 生成加入密钥」得到的一次性密钥
     （pck_ 开头；我不在节点身边时优先用它），还是启动后在 App 里输入节点日志显示的代码；
  4. 要不要从第一次启动就上节点锁（需要 App 给出的锁公钥）；
  5. 路由器能不能给这台机器做一个 UDP 端口转发（能的话，在外面直连更容易成功）。
- 不要把加入密钥或任何密钥打印到对话里；加入密钥只在第一次启动时作为环境变量传入。
- 节点的网页管理默认关闭；除非我要求，不要打开它。要看节点状态或加入代码，用 docker exec -it <容器> paln，或看日志。
- 节点只转发我列出的服务。除了我同意的那个 UDP 端口转发，不要开放任何入站端口。
- 写入每个文件前先给我看内容；执行会改动系统或防火墙的命令前先告诉我。

步骤：
1. 确认 Docker 可用。在 https://github.com/chenqi92/palveni-connect/releases 查最新版本号，
   镜像用 palveni/palveni-node:<版本号>，不要用 latest。
2. 打开 https://connect.palveni.com/v1/info，核对 serverKey 等于
   80056095987ae92843531e29264996cd3f56d1da405c3369e61942b98930e87e；不一致就停下来问我。
3. 建一个工作目录，写 node.toml（参照仓库 deploy/node.toml）：
   control_url = "https://connect.palveni.com"、data_dir = "/data"、server_key = 上面的值、
   name = 节点名；每个服务一段 [[service]]（id、name、kind、target）；
   做了 UDP 端口转发时加 port = <那个端口>。
4. 启动容器：宿主机网络（--network host）、只读根文件系统、去掉全部 capability、
   no-new-privileges、开机自动重启；node.toml 只读挂载到 /etc/palveni-node/node.toml，
   数据卷挂到 /data。用加入密钥时传 PALVENI_NODE_ENROLL_KEY；要上锁时传
   PALVENI_NODE_LOCK_KEYS=<锁公钥>。
5. 看容器日志：用加入密钥的，应显示已加入、在线；用代码加入的，把日志里的代码告诉我（10 分钟内有效）：
   我的手机和这台机器在同一网络时告诉我前 8 位，否则告诉我全部 16 位。我在 App「添加节点」里输入后，
   你确认日志里写的加入账号是我的（写的是别的账号就停下来告诉我），并确认节点已在线。
   用代码加入的节点，30 分钟内可以在 App 里上锁。
6. 加入成功后，把加入密钥从启动配置里去掉（它只能用一次），重建容器，确认节点仍然在线。
最后汇报你改了什么、验证了什么，以及哪些没能完成。
````

### B. 家庭节点（使用自建控制端）

````text
请帮我在这台装有 Docker 的 NAS（或家里一直开着的 Linux 机器）上安装 Palveni Connect 的家庭节点
（https://github.com/chenqi92/palveni-connect），连接到我自己部署的控制端。请遵守：
- 先问我，不要自己猜：
  1. 控制端地址（https://…），以及控制端的签名公钥（在控制端上运行
     palveni-connect key 得到，64 个十六进制字符）；
  2. 要让 App 访问哪些服务、各自的地址和类型（http、https、smb、webdav、subsonic、tcp）；
  3. 节点叫什么名字；
  4. 用哪种方式加入：App 里生成的一次性加入密钥（pck_ 开头；App 的服务器地址要先改成我的控制端），
     palveni-connect-cli enroll-key 生成的密钥（我不在节点身边时优先用这两种），还是启动后在 App 里
     输入节点日志显示的代码；
  5. 要不要从第一次启动就上节点锁（需要锁公钥）；
  6. 路由器能不能给这台机器做一个 UDP 端口转发。
- 不要把加入密钥或任何密钥打印到对话里；加入密钥只在第一次启动时作为环境变量传入。
- 节点的网页管理默认关闭；除非我要求，不要打开它。要看节点状态或加入代码，用 docker exec -it <容器> paln，或看日志。
- 节点只转发我列出的服务。除了我同意的 UDP 端口转发，不要开放任何入站端口。
- 写入每个文件前先给我看内容；执行会改动系统或防火墙的命令前先告诉我。

步骤：
1. 确认 Docker 可用。镜像用 palveni/palveni-node，版本号和控制端一致，不要用 latest。
2. 打开 <控制端地址>/v1/info，核对 serverKey 等于我给的签名公钥；不一致就停下来问我。
3. 写 node.toml（参照仓库 deploy/node.toml）：control_url、data_dir = "/data"、server_key、name、
   每个服务一段 [[service]]；做了 UDP 端口转发时加 port。
4. 启动容器：宿主机网络、只读根文件系统、去掉全部 capability、no-new-privileges、开机自动重启；
   node.toml 只读挂载到 /etc/palveni-node/node.toml，数据卷挂到 /data；按需要传
   PALVENI_NODE_ENROLL_KEY 和 PALVENI_NODE_LOCK_KEYS。
5. 看日志确认已加入、在线（用代码加入的，把代码告诉我：我的手机和这台机器在同一网络时告诉我前 8 位，
   否则告诉我全部 16 位；我在 App 里输入后，你确认日志里写的加入账号是我的）。
6. 加入成功后把加入密钥从启动配置里去掉，重建容器，确认仍然在线。
最后汇报你改了什么、验证了什么，以及哪些没能完成。
````

### C. 控制端

````text
请帮我在这台装有 Docker 的 Linux 服务器上安装 Palveni Connect 的控制端
（https://github.com/chenqi92/palveni-connect），这是一个自部署的连接服务。请遵守：
- 先问我，不要自己猜：
  1. 控制端的公网域名、申请 TLS 证书用的邮箱；
  2. 注册方式：保持关闭（默认，只有管理员能建账号）、只能用邀请码注册、还是开放注册；
  3. 这台服务器是否同时提供数据中转（默认不提供；数据中转更适合放在边缘中转上）；
     提供的话，每条连接限速多少（默认 50 Mbit/s）；
  4. 要不要网页控制台：默认关闭，需要时在服务器上临时开放 1 或 4 小时，只经 SSH 隧道访问；
  5. 要不要给我自己的网站开内部接口（[internal]，只监听内网地址、只允许我给出的来源）；
  6. 之后还要不要部署边缘中转或家庭节点。
- 不要把任何密钥信息（密码、pcs_/pcn_/pce_/pcj_/pck_/pci_ 开头的令牌、私钥）打印到对话里，
  也不要写进服务读取之外的文件；不要关闭 TLS 校验。
- 除非我明确要求，保持远程管理接口和网页界面关闭（[api] admin = false、web = false）；
  如果我要求打开，接口只监听 127.0.0.1，并通过 SSH 隧道访问。除非我要求，不要写 [internal] 段；
  如果我要求，只映射到我给出的内网地址，只允许我给出的来源地址。
- 写入每个文件前先给我看内容；执行会改动系统、防火墙或 DNS 的命令前先告诉我。

步骤：
1. 确认已安装 Docker 和 Docker Compose，并且 TCP 端口 80（申请证书、网络门户检测）、443、3340、3341
   和 UDP 端口 7842 没有被占用；提供数据中转时还要 TCP 3350、3351。镜像用 palveni/palveni-connect:<版本号>
   （在 https://github.com/chenqi92/palveni-connect/releases 查最新版本），不要用 latest。
2. 参照仓库 deploy/ 里的文件建工作目录：connect.toml、compose.yaml、certs/。
3. 为域名申请 TLS 证书（例如用 certbot），把 fullchain.pem 和 privkey.pem 放进 certs/，
   确保 UID 1000 可读；配置自动续期，续期后重启容器。
4. 填 connect.toml：data_dir = "/data"；[api] bind = "0.0.0.0:7270"（只映射到宿主机的 127.0.0.1）；
   [relay.tls] 证书路径；[relay.signal] public_url = "https://<域名>:3341"；
   只有我要数据中转时才写 [relay.data]（public_url 用 3351，按我的回答设 bytes_per_second）。
5. 在 127.0.0.1:7270 前面配 TLS 反向代理（Caddy 或 nginx），对外地址 https://<域名>。
   如果 80 端口也由这个反向代理占用，把 /generate_204 这一个路径转给 127.0.0.1:3340，
   否则 App 会误报网络门户。然后启动：docker compose up -d connect。
6. 用 docker compose exec connect palveni-connect user add --admin <用户名> 建第一个管理员，
   让我在提示时自己输入密码。在主机上安装仓库里的 deploy/palc
   （sudo install -m 755 deploy/palc /usr/local/bin/palc），以后输入 palc 就能打开终端管理界面。
7. 按我对第 2 至 4 题的回答设置：
   - 注册：palveni-connect settings set --registration open|closed；用邀请码时先建渠道
     （palveni-connect channel add <名字>），再发码（palveni-connect channel invite <名字> --uses 10 --days 30）。
   - 数据中转：palveni-connect settings set --data-relay true 打开总开关，再按账号或渠道放开
     （palveni-connect user set <用户名> --data-relay on，或 channel set <名字> --data-relay true）。
   - 网页控制台：需要时用 palveni-connect settings set --web-console 1h 临时开放，
     本机执行 ssh -L 7270:127.0.0.1:7270 <服务器> 后打开 http://127.0.0.1:7270/admin。
8. 验证：curl https://<域名>/v1/info 能返回 serverKey 和信令中转地址；
   docker compose logs connect 没有错误。用 docker compose exec connect palveni-connect key
   打印签名公钥，提醒我保存，家庭节点和边缘中转都要用。
9. 提醒我定期备份 connect-data 数据卷（里面有账号和签名密钥）。
最后汇报你改了什么、验证了什么，以及哪些没能完成；并告诉我如何邀请边缘中转（提示词 D）、
如何接入家庭节点（提示词 B）。
````

### D. 边缘中转

````text
请帮我在这台装有 Docker 的 Linux 服务器上部署 Palveni Connect 的边缘中转
（https://github.com/chenqi92/palveni-connect），接到我已有的控制端。请遵守：
- 先问我，不要自己猜：
  1. 控制端地址（https://…）；
  2. 这台边缘中转的名字和地区（例如 east-1、east），以及它的公网域名、申请 TLS 证书用的邮箱；
  3. 是否在这台上提供数据中转（边缘中转最适合放数据中转），提供的话每条连接限速多少
     （默认 50 Mbit/s）；
  4. 一次性加入令牌（pcj_ 开头）：请我在控制端运行
     palveni-connect edge invite <名字> --region <地区>（或在 palc 的「边缘中转」页按 i）生成。
- 不要把加入令牌或任何密钥打印到对话里；加入令牌只在第一次启动时作为环境变量传入。
- 写入每个文件前先给我看内容；执行会改动系统或防火墙的命令前先告诉我。

步骤：
1. 确认 TCP 80（申请证书）、3340、3341 和 UDP 7842 没有被占用并且对外放行（7842 是客户端默认的，不要改）；
   提供数据中转时还要 TCP 3350、3351。镜像用 palveni/palveni-connect:<版本号>，
   版本号和控制端一致。
2. 为域名申请 TLS 证书，放进 certs/，确保 UID 1000 可读；配置自动续期，续期后重启容器。
3. 参照仓库 deploy/edge.toml 写 edge.toml：control_url、[relay.tls]、
   [relay.signal] public_url = "https://<域名>:3341"；提供数据中转时写 [relay.data]
   （public_url 用 3351，按我的回答设 bytes_per_second），否则删掉这一段。
4. 参照 deploy/compose.yaml 里的 edge 服务启动（命令 relay --edge-config /etc/palveni-connect/edge.toml），
   第一次启动传 PALVENI_EDGE_JOIN_TOKEN。如果这台的 80 端口由反向代理占用，把 /generate_204
   转给 127.0.0.1:3340。
5. 加入成功后，把加入令牌从启动配置里去掉，重建容器。
6. 验证：控制端的 palc「边缘中转」页显示这台在线、有心跳；curl <控制端地址>/v1/info 的中转列表里
   出现这台的地址。提醒我：数据中转还要在控制端打开总开关并按账号放开才会被使用。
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

- 工作流先跑全部检查并构建所有产物：Apple 的 XCFramework 在 macOS 上构建，两个镜像分别在原生的 amd64 和 arm64 机器上编译；家庭节点的 Linux 静态程序和群晖、飞牛安装包分别在原生的 x86_64 和 aarch64 机器上编译、打包，macOS 通用程序在 macOS 上编译。
- 全部成功后才提交版本号、打标签 `v<版本>`、建 GitHub Release（附 XCFramework、节点安装包和 `SHA256SUMS`），为每个文件生成构建来源证明（`gh attestation verify <文件> --repo chenqi92/palveni-connect` 可查），并给镜像打标签。构建失败不会留下标签、Release 或镜像标签。
- 群晖、飞牛安装包用普通的 `tar` 打包，不需要厂商的工具链；`scripts/package/check.sh` 检查包结构，`scripts/package/smoke.sh` 按 DSM、飞牛的方式安装、启动、停止一遍。两者都还没有厂商签名，macOS 程序也还没公证。
- 勾选「只构建不发布」时只做检查和构建。

Docker Hub 需要在仓库里配置 Secret `DOCKERHUB_TOKEN`（有推送权限的访问令牌）；用户名默认 `palveni`，可以用仓库变量 `DOCKERHUB_USERNAME` 改。没有这个 Secret 时只推 GHCR。GHCR 上新建的镜像默认是私有的，第一次发布后要在镜像设置里改成公开。

`crates/connect-tests` 在一个进程里启动控制端、中转、家庭节点和客户端，经真实中转跑真实的 QUIC 隧道。覆盖的场景有：

- 账号隔离；
- 用代码加入节点（短码只在节点所在的网络有效、完整代码在哪里都能用、用过的代码）；
- 伪造和冒用授权；
- 分享范围与撤销；
- 两级中转及其开关；
- 边缘中转及其上报的数据；
- 节点锁（加入时配置、主人 App 设置、轮换、在节点本机重置）；
- 网页控制台的开放时段；
- 运行中的节点改服务（中文名、分享、删除的服务）；
- 节点的本机控制口（用代码加入、服务、作为本机操作的节点锁）；
- 节点网页管理（设置码、密码、限次、`Host` 检查、来自其他网站的请求、管理端口不能当服务、飞牛网关只放行管理员）。

| crate | 内容 |
|---|---|
| `crates/connect-proto` | 身份、授权、设备证书、证明、隧道帧、接口类型 |
| `crates/connect-server` | 控制端、中转、边缘、管理界面、命令行 |
| `crates/connect-node` | 家庭节点、`paln`、节点网页管理 |
| `crates/connect-ui` | 两套终端界面和网页共用的配色、横幅、语言、SVG 截图和样式表 |
| `crates/connect-client` | 客户端库与 `palveni-connect-cli` |
| `crates/connect-tests` | 端到端测试 |

## 许可证

[MPL-2.0](LICENSE)。
