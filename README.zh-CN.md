<div align="center">

<img src="packaging/icons/icon_256.png" alt="" width="96" height="96">

# Palveni Connect

**一台家庭节点就能让 Primuse、Viozi 和 LineBy 访问家里的服务。优先直连，必要时按权限中转。**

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
- **[一个节点供多个 App 使用](#一个节点供多个-app-使用)**。节点只加入一个主人账号。给另一个 App 或家人使用时，按设备批准访问。已有节点可以[在 App 内接入](#在-app-内接入或分享)或[在网站邀请](#让网站管理已有节点)，也可以[请 AI 协助](#用-ai-助手安装)。
- **多地区边缘中转**：新中转用一次性令牌加入；每个端点实测到所有中转的延迟，自动挂在最近的那个上。
- **用自家网站的账号**：已经在运营方网站上有账号的人，直接用那个账号登录；网站通过只在内网应答的内部接口查找、列出、预先建好、修改、删除这些账号（尤其是数据中转权限）。详见[来自其他网站的账号](#来自其他网站的账号)。
- **服务端碰不到你的内容，也不知道你家在哪**：隧道端到端加密，控制端不保存家庭节点的任何网络地址。"节点锁"可以由 App 给每个新节点默认加上，加锁后节点只接受主人自己的密钥签过证书的设备，光有控制端也打不开节点。详见[服务端能看到什么](#服务端能看到什么)。
- **控制端网页控制台默认关闭**。管理员可在服务器终端查看中转和账号。启用网页配置后，还要临时开放 1 或 4 小时。普通用户在「我的家庭」管理共享，无需开启管理员控制台或节点的局域网网页。
- **[安装家庭节点](#家庭节点)**。可用群晖、飞牛、绿联等 NAS，也可用 Linux、macOS、Windows 或 Android 设备。服务名支持中文，可随时添加和修改。

## 目录

- [一个节点供多个 App 使用](#一个节点供多个-app-使用)
  - [官网默认服务器](#官网默认服务器) · [自建控制端](#自建控制端)
  - [扫码或输入接入码](#在-app-内接入或分享) · [发错码和其他常见问题](#管理共享和排查问题)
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

## 一个节点供多个 App 使用

假设 Primuse 已经通过家里的 NAS 听歌，现在想用 Viozi 看 Jellyfin 里的电影、用 LineBy 读 WebDAV 里的书。**保留原节点和主人账号**，在原节点补上缺少的服务，再分别接入两个 App。家庭节点建议用 [0.4.1](https://github.com/chenqi92/palveni-connect/releases/tag/v0.4.1) 或更新版本。默认控制端是 `https://connect.palveni.com`。

**接入码能让别人登录我的账号吗？** 不能。扫码只填入代码，提交后也要等主人批准。接收设备保留自己的账号，只能连接获准的服务。节点所有权、账号管理权、各 App 的订阅和媒体库密码都不会随码转移。共享连接如需数据中转，使用节点主人的额度。

先看 App 的**控制端地址**。只在 NAS 上安装家庭节点、没有改过服务器地址，请走[官网默认服务器](#官网默认服务器)。如果节点和 App 都连到自己或其他运营方部署的服务器，请走[自建控制端](#自建控制端)。不同控制端之间不能互用代码。还没有节点时，先[首次添加节点](#首次添加节点)。

### 官网默认服务器

1. **原 App 保持登录。** 在 Primuse 确认能看到自己的节点和要使用的服务。在 Viozi 或 LineBy 选择「开启远程访问」。已有账号的用户也可以用原来的方式登录。
2. **先刷新目标 App 的节点列表。** 已能看到所需服务就直接选用。看到自动生成的用户名也正常。开启远程访问时，身份服务为该 App 签发登录票据，Connect 首次建档后按身份复用，无需另设密码。即使使用同一个 Apple 账户，三个 App 也可能对应不同的 Connect 账号。
3. **缺少访问权限时**，在原 App 打开「节点共享」，按下方步骤[发码并确认](#在-app-内接入或分享)。只给 Viozi 用 Jellyfin，可以选「分享给其他人」并只勾选 Jellyfin。若双方在同一手机，复制代码切换 App 即可。
4. **没有发码入口时**，可在[个人中心](https://palveni.com/account?tab=connect)通过「我的家庭」[邀请目标设备](#邀请其他-app-或家人)。看不到主人账号时先[关联网站账号](#让网站管理已有节点)。配对会授权网站管理节点和共享，保留各 App 原有的登录身份。不要把关联码发给接收方。

### 自建控制端

1. 在两个 App 里选择节点已加入的同一控制端。Primuse、Viozi 和 LineBy 在自建地址下使用运营方提供的用户名和密码登录。官网的一键开启和个人中心不管理这台服务器。
2. **本人已在两个 App 登录同一主人账号**，直接刷新并选择服务，无需发码或重新添加节点。该账号拥有管理权限，只在自己的设备上登录。已锁定的节点仍需受信任的设备证书。
3. **不同账号或给家人使用**，接收方用自己的普通账号登录。主人按下方步骤[选择范围、发码并确认](#在-app-内接入或分享)，无需搭建网站。请让运营方给没有账号的家人单独开户，别把主人密码交给对方。
4. **旧控制端**可使用运营方提供的家庭管理网站发邀请。没有该入口时，请运营方升级控制端并保留原数据卷、配置和节点归属。只升级 NAS 节点不会增加控制端的发码能力。

### 在 App 内接入或分享

**版本要求**　控制端需为 **0.4.2 或更新版本**，发码和接收的 App 也要支持接入码。控制端、官网服务和 App 分别更新。可查看控制端地址下 `/v1/info` 的 `version` 字段，在两个 App 的「节点共享」确认对应入口。

看不到发码选项时，先确认使用的是拥有节点的普通账号，节点已配置服务。管理员和设备测试账号不能发码。旧会话没有绑定本机设备时，请重新登录并注册设备。

1. **主人选择范围。** 在 iPhone、iPad 或 Mac 的 **Palveni Connect › 节点共享** 选择一种方式。每个码限一台设备，一次使用。
   - **接入我的其他 App 或设备**（`ME-`，5 分钟）。包含自己名下有服务的所有节点和发码时的全部服务。别人分享来的节点、以后新增的节点或服务不自动加入。只给自己的设备用。
   - **分享给其他人**（`SH-`，24 小时）。展开一个节点，只勾选要分享的服务，选择 1、7、30 天或「直到撤销」，点「生成分享码」。只想给自己的另一个 App 开放部分服务，也选这一项。限期从发码时开始。
2. **接收方申请。** 在同一控制端登录自己的账号，打开 **节点共享**，点「扫描二维码」或输入含前缀的完整代码，再点「申请访问」。扫码只填入代码。相机不可用、在同一手机切换 App 或使用 Apple TV 时，直接输入代码。不要用「添加节点」。
3. **主人再次验证。** 保持双方的「节点共享」打开，核对两端的六位数字、申请账号、App、设备、服务和期限。只有确认是自己要连接的设备时才允许本人接入。点「验证并允许」，在发码的原设备完成系统验证，例如面容 ID、触控 ID 或设备密码。两种码都需要验证，无需输入 Connect 密码。数字不符、发错人或收到陌生申请时点「取消」。没有可用的系统验证时，先设置设备密码或使用网站邀请。
4. **已锁定的节点还要在本机批准。** 在接入码过期前完成[本机审批](#已锁定节点如何审批)，逐个节点核对申请 ID 和接收设备指纹。未锁定的节点在原设备确认后即可使用。锁状态不明时先让节点上线并同步。
5. **验证与撤销。** 在接收方刷新，返回节点列表选服务，再用媒体库或文件服务自己的凭据登录。主人可在「已授权设备」按节点和设备「撤销此设备的访问权限」，其他已批准的设备不受影响。同一设备在同一节点重新获批会替换原范围和期限，需选全要保留的服务。

### 首次添加节点

1. 在 Primuse 的音乐源、Viozi 的媒体源或 LineBy 的书源页打开 **Palveni Connect**，选「开启远程访问」或登录已有账号。选定其中一个账号作为节点主人。
2. 在家中常开的设备上[安装家庭节点](#家庭节点)。打开节点管理页的「账号」显示加入码，或在 `paln` 的「账号」页按 `c`。回到主人 App 点「添加节点」，10 分钟内输入代码。同一网络可输前 8 位，其他情况用完整 16 位。无屏设备也可在主人 App 的「添加节点」里生成一次性加入密钥（`pck_…`），1 小时内传给节点首次启动。两种方式任选其一。
3. 在节点的「服务」页添加要用的服务，填写从节点能访问的地址和端口。比如 Jellyfin 和节点在同一台 NAS 上可填 `127.0.0.1:8096`，在另一台机器上就填那台机器的局域网地址和端口。确认 App 里的节点显示在线，服务列表正确。
4. 点服务添加源，或在已有源的 **Palveni Connect** 设置中选节点和服务，按原来的方式登录媒体库或文件服务。只在主人账号下使用，到这里就完成了。

### 让网站管理已有节点

1. 登录 [Palveni 个人中心 › Palveni Connect](https://palveni.com/account?tab=connect)，按提示完成邮箱验证，打开 **我的家庭**。如果主人账号和节点已列出，直接[创建邀请](#邀请其他-app-或家人)。
2. 在节点主人的 App 中打开 **Palveni Connect › 节点共享 › 关联网站账号**。把 16 位关联码填到网站的「关联 App」，回到生成代码的设备，核对网站账号后点「确认配对」。请在 5 分钟内完成。
3. 刷新「我的家庭」，找到主人账号下的节点。一个网站账号可以管理多个 App 账号，逐个关联即可。关联只授予网站管理权限，节点归属和登录方式保持原样。若节点还没加入任何账号，也可在网站目标账号下点「添加节点」，此处必须输入节点的完整 16 位加入码。

### 邀请其他 App 或家人

1. **主人在网站发邀请。** 在「我的家庭」找到节点，点「共享」，只勾选对方需要的服务。自己用选「我的其他 App」，给家人用选「家庭成员」。选择 1、7、30 天或「直到撤销」，点「创建邀请」。把一次性邀请码私下交给接收方，保留网站页面等待申请。
2. **接收方在要使用的设备上申请。** 在目标 App 登录同一控制端上的另一个 Connect 账号，打开 **Palveni Connect › 节点共享**，输入网站生成的完整 16 位一次性邀请码，点「申请访问」。只接收邀请无需关联网站。保留「等待主人确认」页面，方便核对设备指纹。
3. **主人核对并批准。** 回到网站刷新，核对申请账号、App、设备名、设备指纹、服务和期限。指纹要与申请设备上显示的一致。未锁定节点点「同意」并确认，已锁定节点按[本机审批步骤](#已锁定节点如何审批)操作。信息不符就拒绝。主人 App 里的「确认配对」只用于关联网站。
4. **接收方验证。** 刷新「节点共享」，看到「已获准访问」后返回节点列表，选共享服务添加或绑定源，用该服务自己的账号登录。切到移动网络或其他外网再打开一次，确认实际能播放或阅读。

**邀请码和访问期限分开计算。** 「我的其他 App」最多 5 分钟，「家庭成员」最多 24 小时，申请和批准都要在页面显示的截止时间前完成。每个码只能由一台设备使用。另一台设备要重新邀请和批准。给同一台设备调整范围时，新批准的服务和期限会替换它在该节点上的旧权限，请一次勾全仍要保留的服务。

| 手里的代码 | 在哪里用 |
|---|---|
| App 生成的 `ME-` 本人接入码或 `SH-` 分享码 | 接收方「节点共享」扫码或输入完整代码，回发码设备核对并验证 |
| 节点显示的加入码 | 主人 App 或网站的「添加节点」，只用于首次加入账号 |
| 主人 App 生成的关联码 | 网站「关联 App」，然后回原设备确认 |
| 网站「共享」生成的邀请码 | 接收方 App 的「节点共享 › 申请访问」 |
| 管理员发的注册邀请码 | 注册 Connect 账号时填写，不能用来申请节点访问 |

### 已锁定节点如何审批

在节点本机用运行该节点的配置和数据目录执行。先列出申请，核对信息后，将示例中的 `fi_…` 换成列表中的完整**邀请 ID**（App 接入码的申请以 `fa_` 开头），将路径换成节点已信任的锁公钥所对应的**锁私钥文件**。按提示手动输入申请设备上的指纹。

```sh
palveni-node sharing list
palveni-node sharing approve fi_… --key /path/to/owner-lock.key
```

用 [NAS Compose 模板](deploy/node-compose.yaml) 时，第一条命令是 `docker exec -it palveni-node palveni-node sharing list`。审批也要加 `docker exec -it palveni-node` 前缀，`--key` 使用容器内可读的路径。仅在审批时按需只读挂载该文件。只有锁公钥、缺少对应私钥或没有节点命令行时，请联系持有密钥的节点管理员，保留原锁。网站提示锁状态未知时，先让节点升级、上线并同步，再刷新页面。

### 管理共享和排查问题

| 遇到的情况 | 如何处理 |
|---|---|
| 发错了码，或出现陌生申请 | 发码设备上点「取消」。网站邀请用「取消邀请」或「拒绝」。核对数字、设备或服务不符时不要批准。即使完成系统验证，也只能证明主人确认了操作，仍需亲自核对接收设备。 |
| 已经误批 | 在 App「节点共享 › 已授权设备」逐个节点撤销该设备，另行取消仍待本机审批的请求。控制端停止签发新授权，在线节点下次同步时关闭相应连接。已下载的文件不会被收回。 |
| 扫过码却仍在等待 | 接收方还要点「申请访问」。请回到发码的原设备刷新并验证。没有设备密码时先设置系统验证。无法使用原设备时等旧码失效，再用有权限的设备重新发码。 |
| 提示代码无效，或想再加一台设备 | 确认控制端一致、代码类型正确且保留前缀。已申请、取消或过期的码不能再用。重新发码并在截止前完成批准。码过期不会自动撤销已生效的访问。 |
| 本人接入后只有部分节点能用 | 未锁定的节点可以先用，已锁定节点需[逐个在本机批准](#已锁定节点如何审批)。以后新增的服务需要重新选择并批准。 |
| 家人能连上服务，但希望限制文件访问 | 给家人创建独立的媒体库或文件服务账号，在服务里设置目录和读写权限。没有配置登录验证的服务，获准连接后可能直接看到内容。 |

- **在网站收回权限。** 主人可以取消未使用的邀请、拒绝申请，或对已生效的共享点「撤销访问」。接收方关联自己的网站账号后，可在「收到的共享」里点「退出共享」。撤销或退出会影响该账号在这份共享下的所有设备。「解除关联」只取消网站代管，已有共享仍然有效。
- **看不到节点或服务。** 核对主人账号、目标 App 登录的控制端和申请设备。确认节点在线、服务已添加并被勾选。代码过期或已被使用时请主人重新邀请。登录的就是主人账号时，直接刷新节点列表即可。
- **看得到却打不开。** 先核对服务地址、端口、协议和登录凭据，再检查本机是否获批、共享是否过期、该 App 是否有使用权限。邀请不会开通其他 App 的权限或数据中转。直连失败时还要看[节点主人的中转额度](#中转用量和并发限制)。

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
    Control-->>App: 签名授权（最长 10 分钟）+ 节点公钥和可用中转
    App->>Relay: 经中转向节点 N 发起 QUIC 握手
    Relay->>Node: 转发密文
    App-->>Node: 在加密连接里互相告知地址
    App-->>Node: 双方同时向对方的地址发包
    Note over App,Node: QUIC 切到直连路径，中转退出
    App->>Node: 出示授权，之后每条 TCP 连接一条流
    Node->>Node: 离线验证授权，转发到 127.0.0.1:4533
```

1. 每个 App 安装、每个家庭节点都有自己的 Ed25519 密钥，公钥就是它在网络上的地址。
2. 家庭节点向控制端同步可用的中转和服务列表。节点从不上报自己的网络地址。
3. App 向控制端申请**授权**。控制端核对账号、App、设备和服务范围后签发，写明节点、设备公钥、可用服务及能否经中转传数据。授权最长 10 分钟，受共享和 App 权限的到期时间限制。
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
    A["App<br/>Primuse、Viozi、LineBy"]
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

- 信令中转每条连接默认限速 8 KiB/s，只用于建立连接。
- 数据中转只接受有额度的账号（账号自己的，或所在注册渠道给的）；节点主人有额度时，被分享的人访问这个节点也能用，用的是节点主人的额度。数据中转还要运营方打开开关才生效。
- 数据中转同样对每条连接限速，默认 50 Mbit/s（控制端和边缘中转都在 `[relay.data]` 里用 `bytes_per_second`、`burst_bytes` 调整，写 `"unlimited"` 则不限），几个用量大的人挤不掉其他人。
- 授权里带一个 `relay` 标记。没有这个标记时，节点只在直连建立后才转发数据。
- 节点可用数据中转时优先使用数据中转。用量和并发限制见[中转用量和并发限制](#中转用量和并发限制)。

**边缘与选路**：

- 边缘中转用一次性令牌加入一次（`palveni-connect edge invite`），之后每 10 秒心跳一次。中转目录只列出已启用、并且最近有心跳的边缘。
- 端点实测到每个中转的延迟，挂在最近的那个上，并带迟滞避免来回切换。不在同一个地方的节点和手机会各自选离自己最近的中转，不需要按域名做就近解析。
- 官方服务只需配置一个地址，App 和节点会[自动选择入口](#多个入口)。信令中转有备用路径时，建连失败可改走备用信令。

**账号与隔离**：

- 节点加入账号有两种方式：代码方式是节点显示 `KX7M-4QPD-9WTH-C3NB`，主人在已登录的 App 里输入，节点永远见不到密码；无界面的安装用一次性密钥。和节点在同一网络里输入前 8 位就够了；在别处要输入全部 16 位，所以猜中短码也不能从远处收走别人的节点（见[用代码加入](#用代码加入)）。
- 注册设备和节点都要对一次性挑战签名。
- 分享到具体服务，可设到期。撤销分享、删除设备、停用或注销账号都会产生撤销记录，节点在一次同步（15 秒）内收到并断开正在用的隧道。
- 节点不存在或账号没有该节点的访问权时返回 404。App 权限过期或会话和设备所属 App 不符时，申请授权可能返回 403。各类令牌前缀不同、分表保存、只存哈希。

## 关联项目

| 项目 | 是什么 | 如何使用 Palveni Connect |
|---|---|---|
| [Primuse](https://github.com/chenqi92/primuse) | iOS、macOS、Apple TV 音乐播放器，支持 NAS、媒体服务器、网盘、WebDAV 等音乐源 | 每个源多一种"远程访问方式"：经家庭节点访问家里的 Navidrome、Jellyfin、SMB、WebDAV |
| Viozi | 视频播放器 | 通过家庭节点访问家里的 Jellyfin 等媒体库 |
| LineBy | 阅读 App | 经同一个家庭节点访问书库服务 |
| Palveni Server | 自部署媒体服务器 | 密钥文件格式相同（`palveni-ed25519-secret-v1:`），但不要两边共用同一个密钥文件 |
| [iroh](https://github.com/n0-computer/iroh) | 支持直连、中转、多路径的 QUIC 传输库 | 底层传输；Palveni Connect 在它之上加了账号、授权、分享、两级中转和边缘 |

## 其他项目如何接入

媒体服务器的源地址不用改。Palveni Connect 只是多出来的一种访问方式，和"直连"、群晖 QuickConnect 这类厂商通道并列。

1. **配置**：在源编辑页的远程访问里加一项"Palveni Connect"，只保存节点 id 和服务 id（例如节点"家里 NAS"、服务 `navidrome`）。真实的目标地址留在节点上。
2. **运行时**：打开隧道，把服务转发到本机回环端口，再把现有客户端代码指向 `http://127.0.0.1:<端口>`。联网代码不用改别的。
3. **选路**：在家时仍然优先局域网地址，出门才走隧道。`Tunnel::path()` 能告诉你当前是直连还是中转，走中转时 App 可以降低码率。
4. **设备和共享**。每个 App 安装生成一把密钥，放进钥匙串。登录后在当前会话注册该设备（`ControlApi::register_device`），再获取本机可用的节点。跨 App 共享按[家庭管理接口](#网站管理家庭节点)申请，避免跨 App 复用设备 ID、会话或密钥。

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
    let node = api.nodes().await?.into_iter()
        .find(|node| node.services.iter().any(|s| s.id == "navidrome"))
        .expect("当前设备可用的 Navidrome 服务");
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
  .package(url: "https://github.com/chenqi92/palveni-connect", exact: "0.4.3")
  ```

- tvOS 模拟器的切片只有 arm64：Rust 没有 x86_64 tvOS 模拟器的预编译标准库。tvOS App 的目标（以及挂在它上面的测试目标）要设 `EXCLUDED_ARCHS[sdk=appletvsimulator*] = x86_64`，否则面向通用 tvOS 模拟器的构建会链接失败。真机和 iOS 模拟器不受影响。

**节点锁**：上了锁的节点只接受带着主人锁密钥签发的证书的设备，所以 App 应当默认给每个节点上锁：

1. 为主人生成一次锁密钥（`lock::generate_lock_key`；Apple 平台用 `DeviceKeychain.lockKeyCreatingIfNeeded()`，存在 iCloud 钥匙串里，主人的所有设备都能拿到）。它永远不发给控制端。
2. 给主人的每台设备签证书（`lock::certify_device`、`signDeviceCertificate` 或 `ConnectClient.certifyThisDevice(with:label:)`），用 `set_certificates` 带上。已锁节点的共享设备由主人在[节点本机审批](#已锁定节点如何审批)时签发限定范围的证书。
3. 如果要让新节点首次启动就上锁，把 `PALVENI_NODE_ENROLL_KEY` 和 `PALVENI_NODE_LOCK_KEYS=<锁公钥>` 一起交给节点。用代码加入的节点在加入后 30 分钟内允许主人设备经隧道设一次锁（`Connector::lock_node` / `ConnectClient.lockNode`）。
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

**只读控制端容器。** 保留 [`deploy/compose.yaml`](deploy/compose.yaml) 中 `connect` 的 `/data` 持久卷和 `/tmp` 临时挂载。旧版 Compose 可在 `connect` 服务下补上 `tmpfs: ["/tmp:rw,noexec,nosuid,nodev,size=8388608,mode=1777"]`，用原项目和原卷重新创建该服务。这样需要写临时日志的 SQLite 镜像在注销带节点或待配对邀请的账号时也有可写空间。

```sh
# 控制端（中转需要正式 TLS 证书，放在 deploy/certs）
docker compose -f deploy/compose.yaml up -d connect
docker compose -f deploy/compose.yaml exec connect palveni-connect user add --admin admin
docker compose -f deploy/compose.yaml exec connect palveni-connect console

# 其他地区的边缘中转（令牌来自 `palveni-connect edge invite east-1 --region east`）
PALVENI_EDGE_JOIN_TOKEN=pcj_... docker compose -f deploy/compose.yaml --profile edge up -d edge

# 家庭节点。先编辑 deploy/node.toml，只保留要提供的服务
docker compose -f deploy/compose.yaml --profile node up -d node
docker compose -f deploy/compose.yaml exec node paln  # 账号页按 c 显示加入码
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

- **官方服务**只填 `https://connect.palveni.com`。App 和家庭节点会探测内置入口的 `/v1/info`，选择先响应且签名公钥匹配的入口，切换网络后重新探测。无需手工更换域名或重新绑定节点。
- **自建服务**只使用自行指定的地址。App 可以通过 `ConnectClient.withAlternates`（Swift 为 `ConnectClient.restore(controlURL:alternateURLs:keychain:)`）配置同一控制端的可信备用入口。会话会带到备用入口。读取和获取新授权可在部分网络故障时重试，可能已送达的写入不会自动重放。家庭节点的 `control_url` 必须与加入时一致。
- **备用信令**与控制端地址分开。控制端列出至少两个信令中转且节点走信令时，节点可维持第二条信令连接。客户端建连失败后可取新授权尝试备用中转。备用信令不会开通数据中转，也不消耗另一份并发名额。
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
- **在网站添加节点**时，无论网络都用完整 16 位。请在「我的家庭」先选定主人账号。已有节点给其他 App 用时，改用[共享邀请](#邀请其他-app-或家人)。
- **不在节点身边时**，仍然推荐用加入密钥（`pck_…`，在 App 里或用 `palveni-connect-cli enroll-key` 生成）：不需要从节点上读代码，部署命令还能让节点从第一次启动就上锁。

大小写、空格、连字符都无所谓。在别的网络里输入短码，回答是 403 `different_network`（`ClientError::DifferentNetwork`，Swift 里是 `ConnectError.DifferentNetwork`）；代码不对或已过期是 404。已经用过的代码，同一个账号再输入（例如请求重试）会再返回那个节点，别的账号输入则回答 409 `code_used`（`ClientError::CodeUsed`、`ConnectError.CodeUsed`），说明已经有人抢先用过。节点会打印它加入的账号；如果不是你的，删掉数据目录里的 `node.key` 和 `node.json`，重新加入。每次尝试不论短码还是完整代码，都按同样的限速计数：按账号、按来源地址，以及所有账号合计。

同一个家里的设备，在控制端看来也可能不在同一网络：一台走 IPv4、另一台走 IPv6，手机用的是移动数据，控制端就在家里的局域网上（它看到的是每台设备各自的内网地址），或者显示代码之后控制端重启过。这些情况下输入完整代码都可以。控制端在反向代理后面时，要在 `[api]` 里设置 `client_ip_header`：否则所有客户端看起来都来自代理，短码在哪里都能用。

旧版节点会把收到的 16 位原样打印出来，输入全部 16 位在哪里都能用。旧版客户端把输入原样发出，`different_network` 会被当成普通的 403 拒绝（`Forbidden`），`code_used` 会被当成 409 服务端错误，都带着服务端的说明。

## 家庭节点

把 `palveni-node` 装在一台能访问目标服务的常开设备上。从 [Releases](https://github.com/chenqi92/palveni-connect/releases) 选择对应平台的安装包。已有节点升级前保留原配置和数据目录，升级后核对主人账号、节点 ID 和服务列表，再[给其他 App 或家人共享](#让网站管理已有节点)。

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
| macOS 13+ | 桌面版 `palveni-node-<版本>-macos-universal.dmg` 或命令行版 `.tar.gz` | 菜单栏和窗口，或 `paln` 与本机网页 |
| Windows 10/11 x86_64 | `palveni-node-<版本>-windows-x86_64-setup.exe` 或便携版 `.zip` | 运行 `PalveniNode.exe` 打开窗口和系统托盘，命令行用 `palveni-node.exe`、`paln.exe` |
| Android 8.0+（闲置手机 / 电视盒子） | `palveni-node-<版本>-android.apk` | 应用内图形界面（概览、服务、账号、日志、节点锁与后台保活中心） |
| 服务器上的 Docker | `palveni/palveni-node`，[`deploy/compose.yaml`](deploy/compose.yaml) | `docker compose exec node paln`，或在主机上装 [`deploy/paln`](deploy/paln) |

未加入账号的节点会等待你在 `paln` 或管理页显示加入码，也可输入一次性加入密钥（`pck_…`）。设置了 `PALVENI_NODE_ENROLL_KEY` 时，节点在第一次启动时直接加入。后续步骤见[首次添加节点](#首次添加节点)。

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

1. 在 UGOS Pro 的 **Docker › 项目 › 创建** 粘贴 [`deploy/node-compose.yaml`](deploy/node-compose.yaml)。群晖 Container Manager 和其他 Docker NAS 也能使用此模板。部署前把示例镜像换成支持共享审批的版本，例如 `image: palveni/palveni-node:0.4.3`。
2. 从容器日志获取**网页设置码**，在局域网打开 `http://<NAS>:7272` 设置密码。在「账号」页另行显示**节点加入码**，按[首次添加节点](#首次添加节点)完成绑定，再添加服务。也可用 `docker exec -it palveni-node paln`。不要将 7272 转发到公网。
3. 已有项目只需在原项目更新镜像并重新部署，保留 `/data` 的原挂载和控制端地址。用 `docker exec palveni-node palveni-node status` 核对升级前后的节点 ID、主人、服务和在线状态。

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

桌面版打开 `.dmg`，将 **Palveni Node** 拖到「应用程序」并运行，在菜单栏打开节点窗口。若希望开机后无需登录就启动，可改用下面的命令行版。两种方式选一种即可。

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

### 中转用量和并发限制

数据中转由运营方开通。所有节点及获准使用它们的设备共用**节点主人账号**的额度。不同 App、家人或边缘地区不会各得一份。配置了限额时，网站「我的家庭」在对应账号下显示用量。

```sh
palveni-connect user quota alice                                            # 查看用量和限制
palveni-connect user quota alice --monthly-bytes 50000000000 --concurrent 3  # 50 GB，3 组授权
palveni-connect user quota alice --concurrent none                          # 只取消并发限制
```

- 月流量按 UTC+8 自然月统计，由节点估算经数据中转收发的服务内容。直连流量不计入。并发按未过期的「节点 + 客户端设备」授权计数，同一组合续期或换中转只算一次，关闭播放后名额可能要等授权过期才释放。
- 省略的选项保留原值，`none` 取消对应限制，`0` 表示可用额度为零。取消月流量限制会清除该用量记录。设置配额前请升级节点，确认能正常同步用量。达到上限或受限节点无法上报时，新连接仍可尝试直连。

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
- 普通账号管理接口只处理关联了已配置身份服务的账号。家庭管理接口还允许网站管理用户明确配对的账号。管理员账号、注册开关和网页控制台仍在服务器上管理。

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

### 网站管理家庭节点

对于自建控制端，多个 App 可分别登录同一主人账号，注册各自的设备并选择已有服务。使用 App 接入码无需网站。若要在网站管理共享，运营方需接入下列家庭管理接口。Primuse、Viozi 和 LineBy 中的「关联网站账号」仅在默认服务下显示。自建网站可直接管理用本站身份登录的普通账号，代管其他账号还需要支持该网站配对流程的客户端。

服务端和节点建议一起升级到 0.4.1 或更新版本。网站后端使用上面的内部接口凭据，以下相对路径都接在 `/internal/v1/family/{provider}/{subject}` 后面。`{account}` 是返回的 Connect 账号 ID。网站登录账号（`direct: true`）直接列出。一个网站身份还可受托管理最多 20 个 App 账号，每个 App 账号一次只能委托一个网站身份。

| 网站后端请求 | 用途 |
|---|---|
| `GET` 基础路径 | 列出账号、节点、邀请、发出和收到的共享及中转用量 |
| `POST /claim` | 传 `{"code":"…","displayName":"Alice"}` 认领 App 关联码，等原 App 确认配对 |
| `DELETE /{account}` | 解除委托，保留账号及共享。网站直接登录的账号不适用 |
| `POST /{account}/enroll` | 传 `{"code":"…"}` 将新节点加到指定账号，必须用完整 16 位加入码 |
| `POST /{account}/invites` | 例如 `{"kind":"app","nodeId":"…","services":["video"]}`。家庭成员用 `member`。至少选一个现有服务 ID，可加 `accessUntil`（Unix 秒）。一次性代码仅在创建时返回 |
| `POST /{account}/invites/{id}/approve` | 核对申请后传 `{}` 批准未锁节点的访问。`approvalMode` 为 `node` 时转到[节点本机](#已锁定节点如何审批)，为 `unknown` 时先确认锁状态 |
| `DELETE /{account}/invites/{id}` | 取消邀请或拒绝申请 |
| `DELETE /{account}/shares/{id}` | 主人撤销共享或接收方退出共享 |

App 用自己的会话调用公开接口。

- 新版 `GET /v1/family/access` 返回当前设备可管理的节点、发出的请求、待核对的接收申请和已授权设备。`POST /v1/family/access` 按 `op` 发码（`personal` 或 `guest`）、申请（`claim`）、验证批准（`confirm`）、取消（`cancel`）或逐设备撤销（`revoke`）。申请和审批绑定当前会话登记的设备。签名由发码设备和受系统验证保护的独立密钥完成，不返回主人会话。

- 以 `POST /v1/family/invites` 和 `{"kind":"web"}` 生成关联码。网站认领后，原 App 核对网站用户并以 `POST /v1/family/invites/{id}/approve` 和 `{}` 确认配对。该接口只确认网站配对。
- 接收方用 `POST /v1/family/claim` 提交 `{"code":"…","deviceId":"…"}`，通过 `GET /v1/family?deviceId=…` 按邀请 ID 跟踪 `claims`。出现 `shareId` 后刷新节点并将返回的 `certificates` 交给客户端。恢复会话时也要刷新证书。
- 旧的 `POST /v1/nodes/{id}/shares` 直接授予账号权限，重写同一份共享会清除逐设备限制。

### 按 App 管理使用权限

`app_channels` 只决定新账号归入哪个注册渠道。要限制某个已有身份可用的 App，网站后端可用 `PUT /internal/v1/identities/{provider}/{subject}/apps/{app}`，请求体如 `{"enabled":true}`，可加 `expiresAt`（Unix 秒）。传 `{"enabled":false}` 停用该 App。

**首次写入后，该账号只允许明确开通且未过期的 App。** 先确认登录票据包含正确的 `app`，逐一配置所有需要保留的 App。自有节点和收到的共享都受限制，签发访问授权时核对登录身份、App 和注册设备。未配置此策略的普通自建密码账号可按原方式使用。

## 服务端能看到什么

Palveni Connect 的设计目标是：运营控制端的人（包括服务器主人自己），以及攻破控制端的人，都看不到、也碰不到用户的数据。

| 控制端保存的 | 控制端不保存的 |
|---|---|
| 用户名、密码哈希、注册渠道和邀请码（只存哈希） | 隧道里传的任何东西：隧道在 App 和节点之间端到端加密 |
| App 安装和家庭节点的设备名、平台和公钥 | Navidrome、SMB、WebDAV 等服务自己的密码 |
| 节点名称、服务 ID、名称、类型和选用的中转 | 服务的 `target` 地址，只留在节点的配置或服务列表里 |
| 分享：谁能在什么期限内打开哪个节点的哪些服务 | 家庭节点的网络地址，公网的和家里局域网的都不存（旧版本存过，升级时会抹掉） |
| 网站委托关系、申请设备、锁公钥和已锁节点为共享设备签发的证书 | 节点身份私钥、主人的锁私钥 |
| 审计记录、最近在线时间、中转用量和限额 | 媒体文件和书库内容 |

和所有服务器一样，控制端和中转在连接存续期间能看到连接来自哪个地址。它们只在内存里拿来做限速，不保存；默认日志级别下，日志按公钥称呼设备和节点，从不记录 IP 地址。唯一的例外也不保存地址：节点的代码等待批准期间（最多 10 分钟），数据库里存着节点所在网络的哈希，用来核对短码是在哪里输入的；哈希的密钥只在控制端进程的内存里，代码批准后这条哈希就删掉。

**没有节点锁时**，授予访问权要信任控制端：节点接受的授权由它签发。掌握控制端的人（运营方或入侵者）可以给自己的设备签授权，打开任何没上锁的节点，能用到什么程度取决于那些服务自己的密码。他们仍然读不到别人的隧道。

**有了节点锁**，节点还要求设备持有只在主人手里的锁密钥签发的证书。控制端仍能不给、撤回访问权，但再也无法授予访问权。App 可以默认给每个节点上锁（见[节点锁](#其他项目如何接入)）：

- **加入时上锁**。在本机为新节点设置 `PALVENI_NODE_LOCK_KEYS`（只填锁公钥）。启动前确认主人设备能出示证书。以后给其他设备审批共享要用对应锁私钥。
- **首次使用时上锁**：用节点上显示的代码加入的节点，在加入后 30 分钟内，接受授权里注明是主人的设备经隧道设一次锁。这 30 分钟里要信任控制端说谁是主人；锁一旦设好，控制端签发的任何东西都改不了它；
- **之后**：只有当前锁密钥签名的请求，或在节点本机操作（`palveni-node lock set`；锁密钥丢失时用 `palveni-node lock reset`），才能改锁。

## 隔离

很多人共用同一个控制端和同一批中转，但谁也碰不到别人的流量和节点：

- **中转只转发端到端加密的数据包**：隧道是 App 和节点之间的 QUIC，中转看到的只是发给某个端点公钥的密文，手里也没有任何能解开它的密钥。
- **端点用自己的密钥向中转证明身份**：每条连到中转的连接，一开始都要证明自己持有所声称的密钥。中转只把发给某把公钥的包交给证明过这把公钥的连接，并给连接发出的每个包标上这条连接自己的公钥；所以谁也收不到别人的流量，也冒充不了别人发包，硬塞进隧道的东西过不了加密校验。
- **一个节点归一个账号所有**。其他账号只能访问获准共享的服务。通过家庭邀请获批的设备各有自己的服务范围和访问期限。
- **已锁节点还要验证设备证书**。主人使用节点信任的锁私钥在本机签发证书，控制端可将证书交给对应设备，锁私钥留在本地（见[服务端能看到什么](#服务端能看到什么)）。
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

# 在本机设置 ENROLL_KEY 为一次性加入密钥，LOCK_PUBLIC_KEY 为 keygen 输出的锁公钥
PALVENI_NODE_ENROLL_KEY="${ENROLL_KEY:?}" PALVENI_NODE_LOCK_KEYS="${LOCK_PUBLIC_KEY:?}" palveni-node run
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

选一段完整复制给 AI。只需要共享时，普通聊天助手也能逐步引导。安装或检查主机时，使用能操作目标机器的助手。密码、加入密钥、一次性代码、二维码和私钥都留在自己的设备上。

| 你的情况 | 复制哪段 |
|---|---|
| 已有节点，要给另一个 App、新设备或家人用 | [共享已有节点](#共享已有节点) |
| 第一次装家庭节点，使用默认控制端 | [A. 家庭节点](#a-家庭节点使用-connectpalvenicom) |
| 家庭节点连接自己的控制端 | [B. 自建环境的家庭节点](#b-家庭节点使用自建控制端) |
| 自建控制端，管理账号和中转 | [C. 控制端](#c-控制端) |
| 给已有控制端增加一个地区的中转 | [D. 边缘中转](#d-边缘中转) |

### 共享已有节点

````text
请帮我让另一个 App 或家人使用现有的 Palveni Connect 家庭节点。
参考 https://github.com/chenqi92/palveni-connect/blob/main/README.zh-CN.md 的「一个节点供多个 App 使用」。
请按下面顺序协助，每次需要我在网站、App 或终端操作时，告诉我入口和成功标志，等我确认再继续。

1. 先问我用默认还是自建控制端、哪个账号拥有节点、目标 App 和设备、想共享哪些服务和多久。
   按 App 的控制端地址判断。只在 NAS 部署节点、控制端仍用默认地址时，按默认服务操作。两端必须使用同一控制端。
   如果我只是接收邀请，直接从第 4 步开始。如果目标 App 已登录主人账号，先刷新并绑定服务，无需邀请自己。
2. 有主机权限时，先确认现有安装方式和配置。用 palveni-node status 和 palveni-node service list
   核对在线状态、锁和服务。Docker 在原容器里执行。缺服务时只在我确认名称、类型和 host:port 后添加。
   不重复部署、不重新加入、不改已有服务 ID、控制端、数据卷或节点锁。没有主机权限时引导我在节点界面查看。
3. 先核对控制端 /v1/info 的 version 至少为 0.4.2、双方 App 是否有相应入口。单独更新家庭节点不够。
   只在确认是我的设备、且要开放所有自有节点的全部当前服务时，才选「接入我的其他 App 或设备」（ME-，5 分钟）。
   分享给别人或只开放部分服务时，选「分享给其他人」（SH-，24 小时），选一个节点、必要的服务和期限。
   重新审批会替换该设备在此节点上的原权限，先核对所有要保留的服务。
   旧版走网站邀请。默认服务在 https://palveni.com/account?tab=connect 的「我的家庭」管理。
   如果需要代管，指导我在主人 App「节点共享 › 关联网站账号」生成关联码，在网站「关联 App」输入并回原设备确认。
   在网站点「共享」，选服务、对象和期限。自建服务只用运营方自己的管理入口。没有该入口时，请联系运营方，
   不要让我提供主人密码，也不要把自建账号拿到官网配对。
4. 接收方先在同一控制端用自己的账号登录。默认服务可一键开启，无需为自动生成的用户名设密码。
   这三个 App 使用自建地址时，用运营方提供的账号密码登录。没有独立账号时请运营方开户。
   在「节点共享」扫码或输入带前缀的完整接入码，网站邀请则输入 16 位邀请码，然后点「申请访问」。
   一台设备一个码，不用「添加节点」。主人账号已经登录就直接选已有服务。
5. App 发码时，由我在原设备核对双方六位数字、账号、App、设备、服务和期限，亲自点「验证并允许」并完成系统验证。
   网站发邀请时，主人核对申请设备指纹和范围，未锁节点在网站同意。收到陌生申请、发错码或信息不符就取消。
   两条路径的已锁节点都要在本机用 palveni-node sharing list 核对，指导主人亲自运行
   palveni-node sharing approve <邀请ID> --key <本机已有的锁私钥文件路径> 并手输指纹。
   锁状态不明就先检查版本和同步。缺少私钥或指纹不符就停下，不要解锁或代为批准。
6. 让我在接收设备刷新，确认已获准访问，选择节点上的服务添加或绑定源，用服务自己的账号登录，
   再换外网实际播放或阅读。提醒我检查服务自身的文件权限。发错码先取消，误批时在 App 按节点撤销该设备，
   另行取消待审批的请求。网站撤销整份共享会影响接收账号的所有设备。说明已验证和待确认的步骤。

不要索要或回显密码、令牌、私钥、接入码、核对数字或二维码，不要代替我完成系统验证、配对、发送邀请或审批。
````

### A. 家庭节点（使用 connect.palveni.com）

````text
请帮我在装有 Docker 的 NAS 或常开的 Linux 机器上安装 Palveni Connect 家庭节点。
仓库 https://github.com/chenqi92/palveni-connect，默认控制端 https://connect.palveni.com。

1. 先检查 Docker 和已有节点。若已安装，核对原节点的状态和服务，改按 README 中文版「共享已有节点」操作，
   不新建第二个容器、不重新加入、不改动原数据卷或锁。先告诉我计划和脱敏配置，等我确认再修改。
2. 新装时问我节点名称、选哪个 App 账号做主人、每个 App 所需的服务、类型和节点能访问的 host:port。
   例如 Navidrome 用 subsonic、Jellyfin 用 http、书库用 webdav。只配置我指定的服务。
   引导我在主人 App 的源列表里打开 Palveni Connect，开启远程访问或登录。一个节点只加入一次。
3. 从仓库 Releases 选择明确版本的 palveni/palveni-node 镜像（0.4.1 或更新），不用 latest。
   参照 deploy/node.toml 和 deploy/compose.yaml 的 node 服务，设置 control_url = "https://connect.palveni.com"、
   data_dir = "/data"、name，server_key 固定为
   "80056095987ae92843531e29264996cd3f56d1da405c3369e61942b98930e87e"。
   使用内置自动选路，不改成备用域名。公钥不匹配就停下。每个服务用独立的 [[service]]，写 id、name、kind、target。
4. 使用 host 网络、只读根文件系统、cap_drop ALL、no-new-privileges、自动重启，持久化 /data，
   node.toml 只读挂到 /etc/palveni-node/node.toml。默认关闭管理网页，不开放公网端口，不修改路由器。
   如需上锁，先确认主人设备已有证书和对应的本地签名能力，只有锁公钥可传给 PALVENI_NODE_LOCK_KEYS。
5. 让我自行选择一种加入方式。用代码时，启动后指导我在本机执行 docker exec -it <容器> paln，
   「账号」页按 c 显示代码，10 分钟内在主人 App「添加节点」输入（同网前 8 位，其他网络完整 16 位）。
   也可在网站「我的家庭」目标账号下「添加节点」，始终用完整 16 位。
   用密钥时，让我在本机把主人 App 生成的 pck_ 加入密钥仅在首次启动传入 PALVENI_NODE_ENROLL_KEY。
   成功后移除该变量，沿用原卷重建容器，核对节点 ID 不变。不要索要或在对话中显示任何代码、密码、令牌或私钥。
6. 用 docker exec <容器> palveni-node status 确认主人、在线状态、锁和服务列表，账号不符就停下。
   引导我在 App 选服务添加或绑定源，并换外网验证。其他 App 或家人按 README「共享已有节点」逐台邀请，
   由我本人在发码设备或网站核对并批准，已锁节点另在本机审批。最后分开列出已完成的检查和仍待验证的步骤。
````

### B. 家庭节点（使用自建控制端）

````text
请在我的 Docker NAS 或 Linux 主机上配置 Palveni Connect 家庭节点，使用我自建的控制端。
参考 https://github.com/chenqi92/palveni-connect 的 deploy/node.toml 和 deploy/compose.yaml。

1. 先确认 Docker、现有安装、控制端 HTTPS 地址和版本，以及我在控制端运行 palveni-connect key 得到的签名公钥。
   核对 /v1/info 的 serverKey。公钥不符或已有节点指向其他控制端就停下，不要迁移、重新加入或清空数据。
   已有匹配节点只检查状态、服务和共享。任何改动前展示脱敏配置并等我确认。
2. 新装时问我主人账号、节点名、各 App 需要的服务类型和 host:port。指导我在主人 App 选自建服务器并登录。
   镜像 palveni/palveni-node 固定为控制端对应版本。网站逐设备邀请使用 0.4.1 或更新版本。
   App 发码还需要控制端至少为 0.4.2，且两端 App 都支持接入码。
3. 在 node.toml 写 control_url、server_key、data_dir = "/data"、name 和我同意的 [[service]]，
   每项含 id、name、kind、target。用 host 网络、只读根文件系统、cap_drop ALL、no-new-privileges、
   自动重启和持久化 /data，配置只读挂到 /etc/palveni-node/node.toml。默认关闭管理网页，不开放公网端口。
   仅在主人设备能使用证书且我要求上锁时，传 PALVENI_NODE_LOCK_KEYS，值只含锁公钥。
4. 让我在本机用 docker exec -it <容器> paln 的「账号」页按 c，10 分钟内在主人 App「添加节点」输入代码，
   同网可用前 8 位，其他网络用完整 16 位。也可由我本机传入 App 或 palveni-connect-cli enroll-key 生成的
   PALVENI_NODE_ENROLL_KEY，仅首次启动使用，成功后移除并沿用原卷重建。不要索要或显示代码、密码、令牌或私钥。
5. 用 docker exec <容器> palveni-node status 核对主人、在线状态、锁和服务。各 App 都选同一控制端。
   主人账号直接绑定服务。跨账号优先按「共享已有节点」用 App 接入码，区分本人和其他人，由主人核对并完成系统验证。
   旧版用运营方的网站发邀请并核对指纹，未锁定节点在该网站批准。两种方式遇到已锁节点都需本机额外审批。
   由主人亲自运行 palveni-node sharing list，然后用 palveni-node sharing approve <邀请ID> --key <本机锁私钥文件> 审批并手输指纹。
   两种入口都不可用时说明缺少的版本或集成，不要改用官方个人中心、公开内部接口或改成整账号授权。
6. 引导我在每个目标 App 选服务、登录服务并从外网实测，说明改了什么、已验证什么、还有哪些步骤未完成。
````

### C. 控制端

````text
请在这台 Linux 服务器上用 Docker Compose 部署 Palveni Connect 控制端。
参考 https://github.com/chenqi92/palveni-connect 的 deploy/compose.yaml 和 deploy/connect.toml。

1. 先检查已有安装、数据卷、域名、DNS 和反向代理。问我证书邮箱、注册方式、是否启用数据中转、
   每条连接的限速和每个主人账号的额度、是否需要临时网页控制台、自有网站接入或边缘中转。
   先展示计划和脱敏配置，等我确认再改文件、DNS 或防火墙。已有部署先备份，保留原数据卷和签名密钥。
   密码、私钥、令牌和各类邀请码由我在本机处理，不能出现在对话或未脱敏的日志中。
2. 核对 Docker 和 Compose。选仓库 Releases 里明确的 palveni/palveni-connect 版本，不用 latest。
   核对 TCP 80、443、3340、3341 和 UDP 7842 的用途和可达性。仅提供数据中转时映射 TCP 3350、3351。
   申请正式 TLS 证书，certs/ 下 fullchain.pem 和 privkey.pem 供 UID 1000 读取，配置续期后重启容器。
3. 保留只读根文件系统、connect-data:/data 和 connect 服务的 /tmp tmpfs，让 SQLite 临时日志有可写空间。
   connect.toml 设 data_dir = "/data"，容器内 [api] bind = "0.0.0.0:7270"，只发布到宿主机 127.0.0.1。
   填 [relay.tls] 证书路径和 [relay.signal] public_url = "https://<域名>:3341"。
   按需启用 [relay.data]，用 3351，默认每连接 50 Mbit/s，可设 bytes_per_second。
4. 用 HTTPS 反向代理转到 127.0.0.1:7270。入口覆盖 X-Forwarded-For，设置 [api] client_ip_header，
   多层代理只信任已核实的 trusted_proxies。80 端口的 /generate_204 转到 127.0.0.1:3340。
   默认 admin 和 web 都为 false，公网始终排除 /admin 和 /v1/admin 及其子路径。
   如需网页控制台，两项都启用，仅用 SSH 隧道访问，按需用 settings set --web-console 1h 临时开放。
5. 只有我要求自有网站接入才配置身份服务和 [internal]，只映射内网地址、限制来源，服务令牌只交给网站后端。
   家庭管理需网站对接 /internal/v1/family，已锁节点由主人本机审批。按 App 限制访问前先核对要保留的全部 App，
   不要把 app_channels 当作授权。首次写入 App 策略会限制未列出的 App，未经确认不要写入。
6. 先用 docker compose config --quiet 校验，再 docker compose up -d connect。
   后续命令在 docker compose exec connect palveni-connect 后追加。首次部署用 user add --admin <用户名>
   让我自行输入密码，日常使用另建普通账号。管理用 console，也可安装 deploy/palc。
   注册默认关闭。只用注册邀请码时保持 closed，用 channel add 和 channel invite 建渠道、发码。
   只有我要求公开注册时才用 settings set --registration open。
7. 如需数据中转，用 settings set --data-relay true 开总开关，按授权用 user set <用户名> --data-relay on
   或 channel set <渠道> --data-relay true。先查 user quota <主人账号>，仅按我指定的限额设置
   --monthly-bytes <字节数> 和 --concurrent <授权数>。所有节点、App 和访客共用主人额度，直连不计流量。
8. 核对 https://<域名>/v1/info 的 serverKey 与命令 key 的公钥、信令中转列表和脱敏日志。
   说明备份 connect-data、接入节点和增加边缘中转的方法，列出已验证及尚未验证的项目。
````

### D. 边缘中转

````text
请在这台 Docker Linux 服务器上为已有的 Palveni Connect 控制端增加一个地区的边缘中转。
参考 https://github.com/chenqi92/palveni-connect 的 deploy/compose.yaml 和 deploy/edge.toml。

1. 先核对已有部署，问我控制端 HTTPS 地址和版本、边缘名称和地区、域名、证书邮箱、是否提供数据中转及限速。
   先给我看脱敏配置，确认后再修改。不要索要、打印或记录令牌和私钥。
2. 使用与控制端同版本的 palveni/palveni-connect 镜像。确认 TCP 80、3340、3341 和 UDP 7842 可用。
   仅启用数据中转时映射 TCP 3350、3351。配置正式 TLS 证书，UID 1000 可读，自动续期后重启容器。
3. 配置 edge.toml 的 control_url、[relay.tls]、[relay.signal] public_url = "https://<域名>:3341"。
   如需 [relay.data] 则使用 3351 并设置 bytes_per_second（默认 50 Mbit/s）。若有反向代理，
   将 80 端口的 /generate_204 转发至 127.0.0.1:3340。
4. 只在首次加入时，让我在控制端运行 palveni-connect edge invite <名称> --region <地区>，
   在边缘主机本地把 pcj_ 令牌传入 PALVENI_EDGE_JOIN_TOKEN。使用 edge 服务的 relay --edge-config
   /etc/palveni-connect/edge.toml 启动。加入后移除变量，保留原 edge-data 卷重建容器。
5. 核对控制端 palc 的心跳及 /v1/info 中的中转地址。信令列表至少有两个可用地址时，使用信令的家庭节点
   可自动维持备用连接，不必再装节点或换控制端地址。数据中转仍受控制端开关、主人权限及额度限制。
   说明完成的变更，区分上线检查和实际故障切换测试。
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

[MIT](LICENSE)。
