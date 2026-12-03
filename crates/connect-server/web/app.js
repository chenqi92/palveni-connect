// Palveni Connect web console.
//
// Plain JavaScript with no dependencies. Every value from the server is put
// on the page as text (textContent / text nodes), never parsed as HTML. The
// session token lives in this tab's sessionStorage and travels only in the
// Authorization header; there are no cookies.
(() => {
  'use strict';

  const $app = document.getElementById('app');
  const $toasts = document.getElementById('toasts');
  const SVG_NS = 'http://www.w3.org/2000/svg';
  const PAGES = ['overview', 'accounts', 'channels', 'nodes', 'edges', 'settings', 'audit'];

  // ------------------------------------------------------------------ text

  const STRINGS = {
    en: {
      console: 'Control console',
      signInTitle: 'Administrator sign-in',
      username: 'Username',
      password: 'Password',
      signIn: 'Sign in',
      signingIn: 'Signing in…',
      loginNote: 'The web console is off unless enabled in the configuration, and then it opens only for an hour or four at a time from the terminal console. The safest way to use it is an SSH tunnel to a server that listens on 127.0.0.1 only.',
      consoleClosed: 'The web console closed: its time ran out or it was closed on the server. Open it again from the terminal console.',
      notAdmin: 'This account is not an administrator.',
      badLogin: 'Wrong username or password.',
      tooMany: 'Too many attempts. Try again in a few minutes.',
      sessionEnded: 'Your session ended. Please sign in again.',
      signOut: 'Sign out',
      administrator: 'Administrator',
      demo: 'Demo data',
      langCode: 'EN',
      switchLang: 'Switch to Chinese',
      switchTheme: 'Switch between dark and light',
      overview: 'Overview',
      accounts: 'Accounts',
      channels: 'Channels',
      nodes: 'Home nodes',
      edges: 'Edge relays',
      settings: 'Settings',
      audit: 'Audit log',
      overviewSub: 'Accounts, home nodes and relays at a glance.',
      accountsSub: 'Who can sign in, who administers, which channel they joined, and who may use the data relay.',
      channelsSub: 'Sign-up by invite code. Each channel has its own codes, account limit and data-relay policy.',
      nodesSub: 'Home nodes across all accounts and the services they offer.',
      edgesSub: 'Relays in other regions. Apps and nodes measure latency and use the nearest one.',
      settingsSub: 'Server-wide switches. The data relay stays off until you turn it on.',
      auditSub: 'Every change to accounts, relays and settings, newest first.',
      statAccounts: 'Accounts',
      statAccountsSub: '{admins} admin · {disabled} disabled · {devices} app devices',
      statNodes: 'Home nodes',
      statNodesSub: 'online now · {shares} shared',
      statEdges: 'Edge relays',
      statEdgesSub: 'online of {enabled} enabled',
      statDevices: 'App devices',
      statDevicesSub: 'active in the last 15 min',
      statRelay: 'Data relay',
      relayOffSub: 'Off by default · costs bandwidth when on',
      relayOpenSub: 'On for every account',
      relayAllowedSub: 'On for {n} accounts with an allowance',
      on: 'On',
      off: 'Off',
      relayDirectory: 'Relay directory',
      signal: 'Signal',
      data: 'Data',
      noRelays: 'No relays are available right now.',
      recentActivity: 'Recent activity',
      nothingYet: 'Nothing yet.',
      security: 'Security posture',
      secE2e: 'Tunnels are end-to-end encrypted; relays and this server only see ciphertext.',
      secRegistration: 'Self-service registration is {state}.',
      secRemote: 'Remote administration is on (you are using it). Switch it off in the configuration when you are done.',
      secLock: 'Nodes can add a node lock, set from the owner\u2019s app: tunnels then also need a certificate from the owner, so even a compromised server cannot open them.',
      secAddrs: 'This server keeps no network addresses of home nodes; apps find direct paths through the encrypted connection itself.',
      liveRelays: 'Relays · live',
      thisServer: 'this server',
      clientsNow: '{n} clients',
      upFor: 'up {d}',
      rttTo: '{n} ms to this server',
      notReported: 'not reported',
      relaysClients: 'Relays · clients',
      edgesNote: 'The number on a relay is how many clients it has connected now. RTT is the round trip between the edge and this server, measured by the edge on its own heartbeat; no latencies of apps or accounts are collected.',
      uptime: 'Uptime',
      rtt: 'RTT',
      version: 'Version',
      open: 'open',
      closed: 'closed',
      role: 'Role',
      status: 'Status',
      created: 'Created',
      admin: 'Admin',
      member: 'Member',
      active: 'Active',
      disabled: 'Disabled',
      allowed: 'Allowed',
      none: 'None',
      disable: 'Disable',
      enable: 'Enable',
      makeAdmin: 'Make admin',
      removeAdmin: 'Remove admin',
      channel: 'Channel',
      noChannel: 'No channel',
      modeInherit: 'Inherit',
      modeOn: 'On',
      modeOff: 'Off',
      channelGrants: 'channel: on',
      channelDenies: 'channel: off',
      newChannel: 'New channel',
      newChannelTitle: 'New registration channel',
      newChannelBody: 'People sign up with its invite codes. Its accounts follow its data-relay policy unless you set one per account.',
      channelName: 'Name (lowercase letters, digits, -)',
      noteOptional: 'Note (optional)',
      maxAccounts: 'Account limit (optional)',
      create: 'Create',
      signup: 'Sign-up',
      codes: 'Codes',
      note: 'Note',
      enabled: 'Enabled',
      relayOnButton: 'Relay on',
      relayOffButton: 'Relay off',
      signupOnButton: 'Open sign-up',
      signupOffButton: 'Close sign-up',
      newCode: 'New code',
      noChannels: 'No channels yet. Create one, then hand out its invite codes.',
      inviteCodes: 'Invite codes · {name}',
      noCodes: 'No invite codes yet. A new code is shown once.',
      invite: 'Invite',
      state: 'State',
      used: 'Used',
      expires: 'Expires',
      untilRevoked: 'until revoked',
      unlimited: 'unlimited',
      active_: 'Active',
      used_up: 'Used up',
      expired: 'Expired',
      revoked: 'Revoked',
      revoke: 'Revoke',
      revokeCodeTitle: 'Revoke this invite code?',
      revokeCodeBody: 'Nobody can sign up with it any more. Accounts created with it stay.',
      newCodeTitle: 'New invite code for {name}',
      newCodeBody: 'Leave a field empty for no limit. The code is shown once; the server keeps only its hash.',
      maxUses: 'Sign-ups (optional)',
      validDays: 'Valid for days (optional)',
      createCode: 'Create code',
      wholeNumbers: 'Limits are whole numbers; leave a field empty for none.',
      codeTitle: 'Invite code for {name}',
      codeBody: 'Shown once · only its hash is stored · revoke it any time on this page.',
      codeHint: 'People type it in the app when they sign up. Case, spaces and hyphens do not matter.',
      channelRelayOnTitle: 'Turn the data relay on for {name}?',
      channelRelayOnBody: 'Its accounts set to inherit may relay traffic through this server while the operator switch is on.',
      channelRelayOffTitle: 'Turn the data relay off for {name}?',
      channelRelayOffBody: 'Its accounts set to inherit lose it within 15 seconds; accounts set to on keep it.',
      disableChannelTitle: 'Disable channel {name}?',
      disableChannelBody: 'Its invite codes stop working and it grants no data relay. Its accounts keep working.',
      enableChannelTitle: 'Enable channel {name}?',
      enableChannelBody: 'Its invite codes work again while sign-up is on.',
      channelsNoteClosed: 'Registration is closed: an invite code is the only way to sign up. Accounts set to inherit follow their channel’s data relay; changes reach running relays within 15 seconds.',
      channelsNoteOpen: 'Registration is open: an invite code is optional and puts the account in its channel. Accounts set to inherit follow their channel’s data relay; changes reach running relays within 15 seconds.',
      node: 'Node',
      owner: 'Owner',
      lastSync: 'Last sync',
      services: 'Services',
      online: 'Online',
      offline: 'Offline',
      invited: 'Invited',
      edge: 'Edge',
      region: 'Region',
      relays: 'Relays',
      heartbeat: 'Heartbeat',
      address: 'Address',
      actions: '',
      time: 'Time',
      actor: 'By',
      action: 'Action',
      detail: 'Detail',
      localCommand: 'local command',
      inviteEdge: 'Invite edge relay',
      inviteTitle: 'Invite an edge relay',
      inviteBody: 'Creates a one-time join token for a relay in another region. It is shown once and works for 24 hours.',
      name: 'Name',
      regionOptional: 'Region (optional)',
      createToken: 'Create token',
      tokenTitle: 'Join token for {name}',
      tokenBody: 'Shown once · valid for 24 hours · works one time.',
      copy: 'Copy',
      copied: 'Copied to the clipboard',
      handOver: 'Hand it to the edge in its environment, never on a command line:',
      composeNote: 'Or with Docker Compose, put PALVENI_EDGE_JOIN_TOKEN=<token from above> in .env, then:',
      done: 'Done',
      remove: 'Remove',
      removeTitle: 'Remove edge relay {name}?',
      removeBody: 'Its token stops working at once, and nodes move to other relays.',
      noEdges: 'No edge relays yet. Invite one in another region to give distant apps a nearer relay.',
      noNodes: 'No home nodes have joined yet.',
      noAccounts: 'No accounts yet.',
      disableTitle: 'Disable {name}?',
      disableBody: 'Ends its sign-ins and closes every tunnel to and from its devices and nodes, right away.',
      enableTitle: 'Enable {name}?',
      enableBody: 'The account can sign in again.',
      grantTitle: 'Make {name} an administrator?',
      revokeTitle: 'Remove {name} as administrator?',
      adminBody: 'Administrators manage accounts, relays and settings.',
      registrationSetting: 'Open registration',
      registrationDesc: 'When off, accounts come from administrators and channel invite codes only.',
      relaySetting: 'Data relay',
      relayDesc: 'Relays traffic at full speed when two ends cannot connect directly. Uses this server’s bandwidth.',
      openSetting: 'Open to every account',
      openDesc: 'When off, only accounts allowed on their own or through their channel get it.',
      relayOnTitle: 'Switch the data relay on?',
      relayOnBody: 'Accounts with an allowance will relay their traffic through this server, using its bandwidth.',
      relayOffTitle: 'Switch the data relay off?',
      relayOffBody: 'Tunnels relayed through it drop at once; direct connections keep working.',
      openOnTitle: 'Open the data relay to every account?',
      openOnBody: 'Every account will be able to relay traffic through this server.',
      settingsNote: 'Changes reach running relays within 15 seconds and edge relays within one heartbeat.',
      webSetting: 'Web console',
      webOpen: 'Open',
      webOpenDesc: 'Open until {time} ({left} left), then it closes by itself. Close it early from the terminal console.',
      webNote: 'This console is opened and closed only on the server: in the terminal console (Settings) or with palveni-connect settings set --web-console 1h|4h|off. While closed, /admin and the administration API answer 404.',
      saved: 'Saved',
      cancel: 'Cancel',
      confirm: 'Confirm',
      failed: 'Something went wrong: {message}',
      justNow: 'just now',
      minAgo: '{n} min ago',
      hAgo: '{n} h ago',
      dAgo: '{n} d ago',
      sAgo: '{n} s ago',
      never: 'never',
      dur_s: '{n} s',
      dur_m: '{n} min',
      dur_h: '{h} h {m} min',
      dur_d: '{d} d {h} h',
    },
    zh: {
      console: '控制台',
      signInTitle: '管理员登录',
      username: '用户名',
      password: '密码',
      signIn: '登录',
      signingIn: '正在登录…',
      loginNote: '网页控制台默认关闭，需在配置里打开；打开后也只能在终端控制台里临时开放 1 或 4 小时。最安全的用法：服务只监听 127.0.0.1，通过 SSH 隧道打开。',
      consoleClosed: '网页控制台已关闭：开放时间已到，或已在服务器上关闭。请在终端控制台里重新开放。',
      notAdmin: '这个账号不是管理员。',
      badLogin: '用户名或密码不对。',
      tooMany: '尝试次数过多，请过几分钟再试。',
      sessionEnded: '登录已失效，请重新登录。',
      signOut: '退出登录',
      administrator: '管理员',
      demo: '演示数据',
      langCode: '中文',
      switchLang: '切换到英文',
      switchTheme: '切换深色/浅色',
      overview: '概览',
      accounts: '账号',
      channels: '渠道',
      nodes: '家庭节点',
      edges: '边缘中转',
      settings: '设置',
      audit: '审计记录',
      overviewSub: '账号、家庭节点和中转一览。',
      accountsSub: '谁能登录、谁是管理员、来自哪个渠道、谁能用数据中转。',
      channelsSub: '凭邀请码注册。每个渠道有自己的邀请码、账号上限和数据中转策略。',
      nodesSub: '所有账号的家庭节点，以及它们提供的服务。',
      edgesSub: '其他地区的中转。App 和节点实测延迟，自动用最近的。',
      settingsSub: '全局开关。数据中转在你打开之前一直关闭。',
      auditSub: '账号、中转和设置的每一次变更，最新的在前。',
      statAccounts: '账号',
      statAccountsSub: '管理员 {admins} · 停用 {disabled} · 客户端设备 {devices}',
      statNodes: '家庭节点',
      statNodesSub: '当前在线 · 分享 {shares} 个',
      statEdges: '边缘中转',
      statEdgesSub: '在线 / 已启用 {enabled}',
      statDevices: '客户端设备',
      statDevicesSub: '15 分钟内活跃',
      statRelay: '数据中转',
      relayOffSub: '默认关闭 · 打开后消耗带宽',
      relayOpenSub: '对所有账号开放',
      relayAllowedSub: '对 {n} 个有额度的账号开放',
      on: '开',
      off: '关',
      relayDirectory: '中转目录',
      signal: '信令',
      data: '数据',
      noRelays: '当前没有可用的中转。',
      recentActivity: '最近操作',
      nothingYet: '暂无记录。',
      security: '安全状态',
      secE2e: '隧道端到端加密，中转和本服务器只看到密文。',
      secRegistration: '自助注册：{state}。',
      secRemote: '远程管理已打开（你正在使用）。用完请在配置里关闭。',
      secLock: '节点可以开启节点锁（在主人的 App 里设置）：隧道还需要主人签发的证书，即使服务器被攻破也打不开。',
      secAddrs: '本服务器不保存家庭节点的网络地址；App 通过加密连接本身找到直连路径。',
      liveRelays: '中转 · 实时',
      thisServer: '本服务器',
      clientsNow: '{n} 个客户端',
      upFor: '已运行 {d}',
      rttTo: '到本服务器 {n} ms',
      notReported: '未上报',
      relaysClients: '中转 · 客户端数',
      edgesNote: '中转标签上的数字是它当前连接的客户端数。往返是边缘与本服务器之间的往返时间，由边缘在自己的心跳上测得；不收集任何 App 或账号的延迟。',
      uptime: '运行时长',
      rtt: '往返',
      version: '版本',
      open: '开放',
      closed: '关闭',
      role: '角色',
      status: '状态',
      created: '创建时间',
      admin: '管理员',
      member: '成员',
      active: '正常',
      disabled: '已停用',
      allowed: '有额度',
      none: '无',
      disable: '停用',
      enable: '启用',
      makeAdmin: '设为管理员',
      removeAdmin: '取消管理员',
      channel: '渠道',
      noChannel: '无渠道',
      modeInherit: '跟随渠道',
      modeOn: '开',
      modeOff: '关',
      channelGrants: '渠道：开',
      channelDenies: '渠道：关',
      newChannel: '新建渠道',
      newChannelTitle: '新建注册渠道',
      newChannelBody: '大家凭它的邀请码注册。渠道里的账号按渠道的数据中转策略走，也可以逐个账号单独设置。',
      channelName: '名称（小写字母、数字、-）',
      noteOptional: '备注（可空）',
      maxAccounts: '账号上限（可空）',
      create: '创建',
      signup: '注册',
      codes: '邀请码',
      note: '备注',
      enabled: '启用',
      relayOnButton: '开中转',
      relayOffButton: '关中转',
      signupOnButton: '开放注册',
      signupOffButton: '暂停注册',
      newCode: '新邀请码',
      noChannels: '还没有渠道。新建一个，再把它的邀请码发出去。',
      inviteCodes: '邀请码 · {name}',
      noCodes: '还没有邀请码。新生成的邀请码只显示一次。',
      invite: '编号',
      state: '状态',
      used: '已用',
      expires: '到期',
      untilRevoked: '作废前一直有效',
      unlimited: '不限',
      active_: '可用',
      used_up: '已用完',
      expired: '已过期',
      revoked: '已作废',
      revoke: '作废',
      revokeCodeTitle: '作废这个邀请码？',
      revokeCodeBody: '之后不能再用它注册，已用它建好的账号不受影响。',
      newCodeTitle: '为 {name} 生成邀请码',
      newCodeBody: '留空表示不限。邀请码只显示一次，服务器只保存它的哈希。',
      maxUses: '可注册次数（可空）',
      validDays: '有效天数（可空）',
      createCode: '生成邀请码',
      wholeNumbers: '上限要填整数，留空表示不限。',
      codeTitle: '{name} 的邀请码',
      codeBody: '只显示这一次 · 服务器只保存哈希 · 随时可在本页作废。',
      codeHint: '注册时在 App 里输入即可，不区分大小写，空格和连字符可有可无。',
      channelRelayOnTitle: '为渠道 {name} 打开数据中转？',
      channelRelayOnBody: '总开关打开时，渠道里「跟随渠道」的账号可以经由本服务器转发流量。',
      channelRelayOffTitle: '为渠道 {name} 关闭数据中转？',
      channelRelayOffBody: '渠道里「跟随渠道」的账号在 15 秒内失去数据中转；单独设为「开」的账号不受影响。',
      disableChannelTitle: '停用渠道 {name}？',
      disableChannelBody: '它的邀请码失效，也不再给数据中转；渠道里的账号照常使用。',
      enableChannelTitle: '启用渠道 {name}？',
      enableChannelBody: '注册开关打开时，它的邀请码重新可用。',
      channelsNoteClosed: '注册已关闭：只能凭邀请码注册。「跟随渠道」的账号按渠道的数据中转设置走，变更在 15 秒内对运行中的中转生效。',
      channelsNoteOpen: '注册已开放：邀请码可填可不填，填了就进入对应渠道。「跟随渠道」的账号按渠道的数据中转设置走，变更在 15 秒内对运行中的中转生效。',
      node: '节点',
      owner: '主人',
      lastSync: '最近同步',
      services: '服务',
      online: '在线',
      offline: '离线',
      invited: '待加入',
      edge: '边缘',
      region: '地区',
      relays: '中转',
      heartbeat: '最近心跳',
      address: '地址',
      actions: '',
      time: '时间',
      actor: '操作者',
      action: '操作',
      detail: '详情',
      localCommand: '本机命令',
      inviteEdge: '邀请边缘中转',
      inviteTitle: '邀请边缘中转',
      inviteBody: '为其他地区的中转生成一次性加入令牌。只显示一次，24 小时内有效。',
      name: '名称',
      regionOptional: '地区（可空）',
      createToken: '生成令牌',
      tokenTitle: '{name} 的加入令牌',
      tokenBody: '只显示这一次 · 24 小时内有效 · 只能用一次。',
      copy: '复制',
      copied: '已复制到剪贴板',
      handOver: '通过环境变量交给边缘，不要写进命令行：',
      composeNote: '或用 Docker Compose：在 .env 写 PALVENI_EDGE_JOIN_TOKEN=<上面的令牌>，然后：',
      done: '完成',
      remove: '移除',
      removeTitle: '移除边缘中转 {name}？',
      removeBody: '它的令牌立即作废，节点会转到其他中转。',
      noEdges: '还没有边缘中转。在其他地区邀请一个，给远处的 App 一个更近的中转。',
      noNodes: '还没有家庭节点加入。',
      noAccounts: '还没有账号。',
      disableTitle: '停用账号 {name}？',
      disableBody: '立即结束其登录，并关闭进出其设备和节点的全部隧道。',
      enableTitle: '启用账号 {name}？',
      enableBody: '该账号可以重新登录。',
      grantTitle: '授予 {name} 管理员身份？',
      revokeTitle: '取消 {name} 的管理员身份？',
      adminBody: '管理员可以管理账号、中转和设置。',
      registrationSetting: '开放注册',
      registrationDesc: '关闭时只能由管理员建账号，或凭渠道邀请码注册。',
      relaySetting: '数据中转',
      relayDesc: '两端打不通直连时由服务器全速转发，消耗本服务器带宽。',
      openSetting: '对所有账号开放',
      openDesc: '关闭时只给本身开了额度、或所在渠道开了数据中转的账号。',
      relayOnTitle: '打开数据中转？',
      relayOnBody: '有额度的账号的流量将经由本服务器转发，消耗服务器带宽。',
      relayOffTitle: '关闭数据中转？',
      relayOffBody: '正在经它传输的隧道会立即断开，直连不受影响。',
      openOnTitle: '对所有账号开放数据中转？',
      openOnBody: '所有账号都能经由本服务器转发流量。',
      settingsNote: '变更在 15 秒内对运行中的中转生效，边缘中转在下一次心跳生效。',
      webSetting: '网页控制台',
      webOpen: '开放中',
      webOpenDesc: '开放到 {time}（还剩 {left}），到点自动关闭。可在终端控制台里提前关闭。',
      webNote: '网页控制台只能在服务器上开放和关闭：终端控制台的「设置」页，或 palveni-connect settings set --web-console 1h|4h|off。关闭期间 /admin 和管理接口一律返回 404。',
      saved: '已保存',
      cancel: '取消',
      confirm: '确认',
      failed: '出错了：{message}',
      justNow: '刚刚',
      minAgo: '{n} 分钟前',
      hAgo: '{n} 小时前',
      dAgo: '{n} 天前',
      sAgo: '{n} 秒前',
      never: '从未',
      dur_s: '{n} 秒',
      dur_m: '{n} 分钟',
      dur_h: '{h} 小时 {m} 分',
      dur_d: '{d} 天 {h} 小时',
    },
  };

  let lang = localStorage.getItem('pc.lang') ||
    ((navigator.language || 'en').toLowerCase().startsWith('zh') ? 'zh' : 'en');

  function t(key, vars) {
    let text = (STRINGS[lang] && STRINGS[lang][key]) ?? STRINGS.en[key] ?? key;
    for (const [name, value] of Object.entries(vars || {})) {
      text = text.split('{' + name + '}').join(String(value));
    }
    return text;
  }

  // ------------------------------------------------------------------ DOM

  function append(element, children) {
    for (const child of children.flat(Infinity)) {
      if (child === null || child === undefined || child === false) continue;
      element.append(child instanceof Node ? child : document.createTextNode(String(child)));
    }
    return element;
  }

  // Attributes come from this file only; server data goes in as children (text).
  function h(tag, props, ...children) {
    const element = document.createElement(tag);
    for (const [key, value] of Object.entries(props || {})) {
      if (value === null || value === undefined || value === false) continue;
      if (key === 'class') element.className = value;
      else if (key.startsWith('on') && typeof value === 'function') element.addEventListener(key.slice(2), value);
      else element.setAttribute(key, value === true ? '' : String(value));
    }
    return append(element, children);
  }

  const ICONS = {
    overview: [['rect', { x: 3, y: 3, width: 7.5, height: 9, rx: 2 }], ['rect', { x: 13.5, y: 3, width: 7.5, height: 5.5, rx: 2 }], ['rect', { x: 13.5, y: 11.5, width: 7.5, height: 9.5, rx: 2 }], ['rect', { x: 3, y: 15, width: 7.5, height: 6, rx: 2 }]],
    accounts: [['circle', { cx: 9, cy: 8, r: 3.6 }], ['path', { d: 'M2.5 20c.8-3.6 3.4-5.6 6.5-5.6s5.7 2 6.5 5.6' }], ['path', { d: 'M16 4.6a3.5 3.5 0 0 1 0 6.8' }], ['path', { d: 'M18.3 14.7c1.8.8 2.9 2.5 3.2 5.3' }]],
    nodes: [['rect', { x: 3, y: 4, width: 18, height: 7, rx: 2.2 }], ['rect', { x: 3, y: 13, width: 18, height: 7, rx: 2.2 }], ['path', { d: 'M7 7.5h.01M7 16.5h.01M11 7.5h6M11 16.5h6' }]],
    edges: [['circle', { cx: 12, cy: 12, r: 9 }], ['path', { d: 'M3 12h18' }], ['path', { d: 'M12 3c2.4 2.6 3.7 5.6 3.7 9s-1.3 6.4-3.7 9c-2.4-2.6-3.7-5.6-3.7-9S9.6 5.6 12 3z' }]],
    settings: [['path', { d: 'M4 7h9M17.5 7H20M4 17h3M11.5 17H20' }], ['circle', { cx: 15.2, cy: 7, r: 2.3 }], ['circle', { cx: 9.2, cy: 17, r: 2.3 }]],
    channels: [['path', { d: 'M4 7a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v2.3a2.7 2.7 0 0 0 0 5.4V17a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-2.3a2.7 2.7 0 0 0 0-5.4z' }], ['path', { d: 'M14.5 6.5v1.5M14.5 11.2v1.6M14.5 16v1.5' }]],
    audit: [['path', { d: 'M9 6h11M9 12h11M9 18h11' }], ['path', { d: 'M4.5 6h.01M4.5 12h.01M4.5 18h.01' }]],
    logout: [['path', { d: 'M14 4h4a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-4' }], ['path', { d: 'M10 16l-4-4 4-4M6 12h10' }]],
    plus: [['path', { d: 'M12 5v14M5 12h14' }]],
    copy: [['rect', { x: 9, y: 9, width: 11, height: 11, rx: 2.2 }], ['path', { d: 'M5 15V6a2 2 0 0 1 2-2h9' }]],
    check: [['path', { d: 'M5 12.5l4.2 4.2L19 7' }]],
    alert: [['path', { d: 'M12 4 2.8 19.5h18.4z' }], ['path', { d: 'M12 10v4M12 17h.01' }]],
    shield: [['path', { d: 'M12 3l7 3v5c0 4.6-3 8.3-7 10-4-1.7-7-5.4-7-10V6z' }], ['path', { d: 'M9 12l2 2 4-4' }]],
    lock: [['rect', { x: 5, y: 10.5, width: 14, height: 10, rx: 2.2 }], ['path', { d: 'M8 10.5V8a4 4 0 0 1 8 0v2.5' }]],
    relay: [['path', { d: 'M3 12h4l3-7 4 14 3-7h4' }]],
    activity: [['circle', { cx: 12, cy: 12, r: 9 }], ['path', { d: 'M12 7v5l3 2' }]],
    key: [['circle', { cx: 8, cy: 15, r: 4 }], ['path', { d: 'M11 12l9-9M16.5 6.5l3 3M13.8 9.2l2 2' }]],
    trash: [['path', { d: 'M4 7h16M9.5 7V4.5h5V7M6.5 7l1 13h9l1-13' }]],
    power: [['path', { d: 'M12 3.5v7.5' }], ['path', { d: 'M6.6 7.3a7.5 7.5 0 1 0 10.8 0' }]],
    info: [['circle', { cx: 12, cy: 12, r: 9 }], ['path', { d: 'M12 11v5.5M12 7.8h.01' }]],
    sun: [['circle', { cx: 12, cy: 12, r: 4 }], ['path', { d: 'M12 2.5v2M12 19.5v2M2.5 12h2M19.5 12h2M5.3 5.3l1.4 1.4M17.3 17.3l1.4 1.4M5.3 18.7l1.4-1.4M17.3 6.7l1.4-1.4' }]],
    moon: [['path', { d: 'M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z' }]],
    globe: [['circle', { cx: 12, cy: 12, r: 9 }], ['path', { d: 'M3.5 9h17M3.5 15h17M12 3a14 14 0 0 1 0 18M12 3a14 14 0 0 0 0 18' }]],
  };

  function icon(name, size) {
    const svg = document.createElementNS(SVG_NS, 'svg');
    const px = String(size || 18);
    for (const [key, value] of Object.entries({
      viewBox: '0 0 24 24', width: px, height: px, fill: 'none', stroke: 'currentColor',
      'stroke-width': '1.8', 'stroke-linecap': 'round', 'stroke-linejoin': 'round', 'aria-hidden': 'true',
    })) svg.setAttribute(key, value);
    for (const [tag, attributes] of ICONS[name] || []) {
      const part = document.createElementNS(SVG_NS, tag);
      for (const [key, value] of Object.entries(attributes)) part.setAttribute(key, String(value));
      svg.append(part);
    }
    return svg;
  }

  let gradientCount = 0;
  function brandMark(className) {
    const id = 'pc-g' + (++gradientCount);
    const svg = document.createElementNS(SVG_NS, 'svg');
    svg.setAttribute('viewBox', '0 0 32 32');
    svg.setAttribute('class', className || 'brand-mark');
    svg.setAttribute('aria-hidden', 'true');
    const make = (tag, attributes, parent) => {
      const element = document.createElementNS(SVG_NS, tag);
      for (const [key, value] of Object.entries(attributes)) element.setAttribute(key, String(value));
      (parent || svg).append(element);
      return element;
    };
    const defs = make('defs', {});
    const gradient = make('linearGradient', { id, x1: 0, y1: 0, x2: 1, y2: 1 }, defs);
    make('stop', { offset: 0, 'stop-color': '#f0a35e' }, gradient);
    make('stop', { offset: 0.45, 'stop-color': '#d97757' }, gradient);
    make('stop', { offset: 1, 'stop-color': '#7b8cde' }, gradient);
    make('rect', { width: 32, height: 32, rx: 9, fill: '#17171e' });
    make('path', { d: 'M9 21.5 16 9.5l7 12', fill: 'none', stroke: `url(#${id})`, 'stroke-width': 2.4, 'stroke-linecap': 'round', 'stroke-linejoin': 'round' });
    make('path', { d: 'M9 21.5h14', fill: 'none', stroke: `url(#${id})`, 'stroke-width': 2.4, 'stroke-linecap': 'round', 'stroke-dasharray': '2.2 3.2' });
    make('circle', { cx: 16, cy: 9.5, r: 3, fill: '#f0a35e' });
    make('circle', { cx: 9, cy: 21.5, r: 3, fill: '#d97757' });
    make('circle', { cx: 23, cy: 21.5, r: 3, fill: '#7b8cde' });
    return svg;
  }

  function brand(sub) {
    return h('div', { class: 'brand' }, brandMark(),
      h('div', null, h('div', { class: 'brand-name' }, 'PALVENI CONNECT'), h('div', { class: 'brand-sub' }, sub)));
  }

  function pill(text, kind) {
    return h('span', { class: 'pill ' + (kind || '') }, text);
  }

  function toast(message, good) {
    const element = h('div', { class: 'toast ' + (good === false ? 'bad' : 'good') }, icon(good === false ? 'alert' : 'check'), message);
    $toasts.append(element);
    setTimeout(() => element.remove(), 3600);
  }

  // ------------------------------------------------------------------ time

  function now() { return Math.floor(Date.now() / 1000); }

  function ago(at) {
    if (!at) return t('never');
    const seconds = Math.max(0, now() - at);
    if (seconds < 60) return t('justNow');
    if (seconds < 3600) return t('minAgo', { n: Math.floor(seconds / 60) });
    if (seconds < 86400) return t('hAgo', { n: Math.floor(seconds / 3600) });
    return t('dAgo', { n: Math.floor(seconds / 86400) });
  }

  // A heartbeat's age, in seconds under a minute.
  function age(at) {
    if (!at) return t('never');
    const seconds = Math.max(0, now() - at);
    return seconds < 60 ? t('sAgo', { n: seconds }) : ago(at);
  }

  function duration(seconds) {
    seconds = Math.max(0, Math.floor(seconds));
    if (seconds < 60) return t('dur_s', { n: seconds });
    if (seconds < 3600) return t('dur_m', { n: Math.floor(seconds / 60) });
    if (seconds < 86400) return t('dur_h', { h: Math.floor(seconds / 3600), m: Math.floor(seconds / 60) % 60 });
    return t('dur_d', { d: Math.floor(seconds / 86400), h: Math.floor(seconds / 3600) % 24 });
  }

  function when(at) {
    return new Intl.DateTimeFormat(lang === 'zh' ? 'zh-CN' : 'en-US', { dateStyle: 'medium', timeStyle: 'short' })
      .format(new Date(at * 1000));
  }

  // ------------------------------------------------------------------ API

  const session = { token: sessionStorage.getItem('pc.token'), me: null };
  let demo = false;

  class ApiError extends Error {
    constructor(status, message) { super(message); this.status = status; }
  }

  function clearSession() {
    session.token = null;
    session.me = null;
    sessionStorage.removeItem('pc.token');
  }

  async function api(method, path, body) {
    if (demo) return demoApi(method, path, body);
    const headers = {};
    if (body !== undefined) headers['Content-Type'] = 'application/json';
    if (session.token) headers.Authorization = 'Bearer ' + session.token;
    const response = await fetch(path, {
      method, headers, body: body === undefined ? undefined : JSON.stringify(body),
      cache: 'no-store', credentials: 'omit', referrerPolicy: 'no-referrer', redirect: 'error',
    });
    if (response.status === 401 && path !== '/v1/auth/login') {
      clearSession();
      renderLogin(t('sessionEnded'));
      throw new ApiError(401, t('sessionEnded'));
    }
    if (response.status === 404 && path.startsWith('/v1/admin/') && await consoleClosed()) {
      // The administration API vanished: the console's time ran out or it
      // was closed on the server.
      clearSession();
      renderLogin(t('consoleClosed'));
      throw new ApiError(401, t('consoleClosed'));
    }
    if (response.status === 204) return null;
    const data = await response.json().catch(() => null);
    if (!response.ok) throw new ApiError(response.status, (data && data.message) || response.statusText);
    return data;
  }

  // Whether the administration API is gone as a whole (rather than one
  // object not found).
  async function consoleClosed() {
    const probe = await fetch('/v1/admin/settings', {
      headers: session.token ? { Authorization: 'Bearer ' + session.token } : {},
      cache: 'no-store', credentials: 'omit', referrerPolicy: 'no-referrer', redirect: 'error',
    }).catch(() => null);
    return Boolean(probe && probe.status === 404);
  }

  function failed(error) {
    if (error && error.status === 401) return;
    toast(t('failed', { message: error && error.message ? error.message : String(error) }), false);
  }

  // ------------------------------------------------------------------ demo

  // Sample data for screenshots and trying the console out (#demo). It makes
  // no requests at all, so it cannot show or change anything real.
  const DEMO = (() => {
    const at = (secondsAgo) => now() - secondsAgo;
    const day = 86400;
    return {
      me: { id: 'u_demo', username: 'alice', isAdmin: true, dataRelay: true },
      settings: { registration: 'closed', dataRelayEnabled: true, dataRelayOpenToAll: false, webConsoleUntil: now() + 3300 },
      channels: [
        ['early-access', 'First testers', true, true, false, 50, 90],
        ['friends', 'Friends and family', false, true, false, 20, 70],
        ['partners', null, false, true, true, null, 30],
      ].map(([name, note, dataRelay, signupEnabled, disabled, maxAccounts, age], index) => ({
        id: 'ch_demo' + index, name, note, dataRelay, signupEnabled, disabled, maxAccounts, createdAt: at(age * day),
      })),
      invites: [
        ['ch_demo0', 3, 10, 28 * day, 2 * day, false], ['ch_demo0', 5, 5, null, 40 * day, false],
        ['ch_demo0', 0, null, -15 * day, 45 * day, false], ['ch_demo0', 1, 20, null, 60 * day, true],
        ['ch_demo1', 2, null, null, 20 * day, false],
      ].map(([channelId, uses, maxUses, expiresIn, age, revoked], index) => ({
        id: 'ci_demo' + ['4c1d9a7e', '82b0f35d', 'e6a41c09', '17fd2b6a', 'b93e0c58'][index], channelId, uses, maxUses, revoked, createdAt: at(age),
        expiresAt: expiresIn === null ? null : now() + expiresIn,
      })),
      users: [
        ['alice', true, false, 'on', null, 120], ['bob', false, false, 'inherit', 'ch_demo1', 64],
        ['carol', false, true, 'inherit', null, 40], ['dave', false, false, 'inherit', 'ch_demo0', 21],
        ['erin', false, false, 'inherit', 'ch_demo0', 9], ['frank', false, false, 'off', 'ch_demo1', 2],
        ['grace', false, false, 'inherit', 'ch_demo0', 1],
      ].map(([username, isAdmin, disabled, dataRelayMode, channelId, age], index) => ({
        id: 'u_demo' + index, username, isAdmin, disabled, dataRelayMode, channelId, createdAt: at(age * day),
      })),
      nodes: [
        ['home-nas', 'alice', 20, [['navidrome', 'Navidrome'], ['smb', 'Music share'], ['webdav', 'WebDAV']]],
        ['studio-mini', 'alice', 2 * day, [['jellyfin', 'Jellyfin']]],
        ['bob-synology', 'bob', 35, [['navidrome', 'Navidrome'], ['audiostation', 'Audio Station']]],
        ['dave-fnos', 'dave', 8, [['navidrome', 'Navidrome']]],
        ['erin-qnap', 'erin', 50, [['webdav', 'WebDAV']]],
        ['grace-pi', 'grace', 70, [['subsonic', 'Subsonic'], ['smb', 'SMB']]],
      ].map(([name, ownerName, seen, services], index) => ({
        id: 'd_demo' + index, name, ownerName, ownerId: 'u_' + ownerName, platform: 'linux-x86_64',
        online: seen < 90, createdAt: at(30 * day), lastSeenAt: at(seen), relayUrl: 'https://east1.relay.example.com/',
        services: services.map(([id, label]) => ({ id, name: label, kind: 'http' })),
      })),
      edges: [
        ['east-1', 'east', true, true, 6, [9, 2], 38], ['west-1', 'west', true, false, 3 * 3600, [4, 0], 112], ['south-1', 'south', true, null, null, null, null],
      ].map(([name, region, enabled, online, seen, clients, rtt], index) => ({
        id: 'e_demo' + index, name, region, enabled, online: Boolean(online), createdAt: at(5 * day),
        lastSeenAt: seen === null ? null : at(seen), version: online === null ? null : '0.1.0',
        relays: online === null ? [] : [
          { tier: 'signal', url: `https://${name.replace('-', '')}.relay.example.com:3341/` },
          { tier: 'data', url: `https://${name.replace('-', '')}.relay.example.com:3351/` },
        ],
        startedAt: online === null ? null : at(2 * day + 4 * 3600),
        clients: clients ? [{ tier: 'signal', clients: clients[0] }, { tier: 'data', clients: clients[1] }] : [],
        controlRttMs: rtt,
      })),
      audit: [
        [40, 'alice', 'edge.invite', 'e_demo2'], [20 * 60, 'grace', 'user.signup', 'ch_demo0 ci_demo4c1d9a7e'],
        [3 * 3600, null, 'settings.update', '{"dataRelayEnabled":true}'], [5 * 3600, 'alice', 'channel.patch', 'ch_demo0 {"dataRelay":true}'],
        [6 * 3600, 'alice', 'user.patch', 'u_demo5 {"dataRelayMode":"off"}'], [day, 'alice', 'share.upsert', 'home-nas → bob'],
        [2 * day, null, 'edge.join', 'e_demo1'], [3 * day, 'alice', 'user.patch', 'u_demo2 {"disabled":true}'],
        [4 * day, null, 'edge.join', 'e_demo0'], [5 * day, 'alice', 'user.create', 'u_demo6'],
      ].map(([secondsAgo, actorName, action, detail]) => ({
        at: at(secondsAgo), actorId: actorName ? 'u_' + actorName : null, actorName, action, detail,
      })),
    };
  })();

  // What the server derives for an account: its channel's name and whether
  // it has an allowance of its own or through its channel.
  function demoUser(user) {
    const channel = DEMO.channels.find((c) => c.id === user.channelId);
    const viaChannel = Boolean(channel && channel.dataRelay && !channel.disabled);
    return {
      ...user, channel: channel ? channel.name : null,
      dataRelayAllowed: user.dataRelayMode === 'on' || (user.dataRelayMode === 'inherit' && viaChannel),
    };
  }

  function demoInviteState(invite) {
    if (invite.revoked) return 'revoked';
    if (invite.expiresAt !== null && invite.expiresAt <= now()) return 'expired';
    if (invite.maxUses !== null && invite.uses >= invite.maxUses) return 'used_up';
    return 'active';
  }

  function demoChannel(channel) {
    const invites = DEMO.invites.filter((i) => i.channelId === channel.id);
    return {
      ...channel, accounts: DEMO.users.filter((u) => u.channelId === channel.id).length,
      activeInvites: invites.filter((i) => demoInviteState(i) === 'active').length,
    };
  }

  async function demoApi(method, path, body) {
    const data = DEMO;
    const [route, query] = path.split('?');
    const parts = route.split('/').filter(Boolean);
    if (route === '/v1/me') return data.me;
    if (route === '/v1/auth/logout') return null;
    if (route === '/v1/admin/settings') {
      if (method === 'PATCH') Object.assign(data.settings, body);
      return { ...data.settings };
    }
    if (route === '/v1/admin/users') return data.users.map(demoUser);
    if (parts[2] === 'users' && method === 'PATCH') {
      const user = data.users.find((u) => u.id === decodeURIComponent(parts[3]));
      const { channel, ...rest } = body;
      Object.assign(user, rest);
      if (channel !== undefined) {
        const found = data.channels.find((c) => c.name === channel || c.id === channel);
        user.channelId = found ? found.id : null;
      }
      return demoUser(user);
    }
    if (route === '/v1/admin/channels' && method === 'POST') {
      const channel = { id: 'ch_demo' + data.channels.length, name: body.name.toLowerCase(), note: body.note || null, dataRelay: false, signupEnabled: true, disabled: false, maxAccounts: body.maxAccounts ?? null, createdAt: now() };
      data.channels.push(channel);
      return demoChannel(channel);
    }
    if (route === '/v1/admin/channels') return data.channels.map(demoChannel);
    if (parts[2] === 'channels' && parts[3]) {
      const channel = data.channels.find((c) => c.id === decodeURIComponent(parts[3]));
      if (parts[4] === 'invites' && method === 'POST') {
        const invite = { id: 'ci_demo' + data.invites.length + 'b27e90d4', channelId: channel.id, uses: 0, maxUses: body.maxUses ?? null, revoked: false, createdAt: now(), expiresAt: body.validDays ? now() + body.validDays * 86400 : null };
        data.invites.unshift(invite);
        return { code: 'DEMO-7QK2-M9XD', invite: { ...invite, state: demoInviteState(invite) } };
      }
      if (parts[4] === 'invites') {
        return data.invites.filter((i) => i.channelId === channel.id).map((i) => ({ ...i, state: demoInviteState(i) }));
      }
      Object.assign(channel, body);
      return demoChannel(channel);
    }
    if (parts[2] === 'invites' && method === 'DELETE') {
      const invite = data.invites.find((i) => i.id === decodeURIComponent(parts[3]));
      invite.revoked = true;
      return null;
    }
    if (route === '/v1/admin/nodes') return data.nodes.map((node) => ({ ...node }));
    if (route === '/v1/admin/edges' && method === 'POST') {
      data.edges.push({ id: 'e_demo' + data.edges.length, name: body.name, region: body.region || null, enabled: true, online: false, relays: [], createdAt: now(), lastSeenAt: null, version: null });
      return { joinToken: 'pcj_DEMO-not-a-real-token-q8sXo4dZbN9uL5eWfGaT', expiresAt: now() + 86400 };
    }
    if (route === '/v1/admin/edges') return data.edges.map((edge) => ({ ...edge }));
    if (parts[2] === 'edges' && parts[3]) {
      const id = decodeURIComponent(parts[3]);
      if (method === 'DELETE') { data.edges = data.edges.filter((edge) => edge.id !== id); return null; }
      const edge = data.edges.find((e) => e.id === id);
      Object.assign(edge, body);
      if (!edge.enabled) edge.online = false;
      return { ...edge };
    }
    if (route === '/v1/admin/audit') {
      const limit = Number(new URLSearchParams(query || '').get('limit') || 100);
      return data.audit.slice(0, limit);
    }
    if (route === '/v1/admin/overview') {
      const users = data.users;
      // Joined and enabled; an invitation nobody redeemed is not a relay yet.
      const enabled = data.edges.filter((edge) => edge.enabled && edge.relays.length > 0);
      return {
        version: '0.1.0', serverKey: '7aa95f00ab307937e2086d7a1f4e3c87228ac932a670ec8e6d9102e601467fe2',
        settings: { ...data.settings },
        relays: {
          signal: [{ url: 'https://connect.example.com:3341/', name: 'main', region: 'central' },
            ...enabled.filter((e) => e.online).map((e) => ({ url: e.relays[0].url, name: e.name, region: e.region }))],
          data: data.settings.dataRelayEnabled ? [{ url: 'https://connect.example.com:3351/', name: 'main', region: 'central' },
            ...enabled.filter((e) => e.online).map((e) => ({ url: e.relays[1].url, name: e.name, region: e.region }))] : [],
        },
        accounts: { total: users.length, admins: users.filter((u) => u.isAdmin).length, disabled: users.filter((u) => u.disabled).length, dataRelayAllowed: users.map(demoUser).filter((u) => u.dataRelayAllowed).length },
        nodes: { total: data.nodes.length, online: data.nodes.filter((n) => n.online).length },
        clients: 14, clientsActive: 9, shares: 3,
        edges: { total: data.edges.length, enabled: enabled.length, online: enabled.filter((e) => e.online).length },
        localRelays: {
          version: '0.1.0', startedAt: now() - 3 * 86400 - 5 * 3600, reportedAt: now() - 4,
          clients: [{ tier: 'signal', clients: 14 }, { tier: 'data', clients: 3 }],
        },
      };
    }
    throw new ApiError(404, 'not found');
  }

  // ------------------------------------------------------------------ routing

  // Dark or light: the console's choice, else the system's. A demo link may
  // pick one with ?theme=dark|light (used for screenshots).
  function applyTheme() {
    const query = new URLSearchParams(location.hash.split('?')[1] || '');
    const chosen = (demo && query.get('theme')) || localStorage.getItem('pc.theme');
    if (chosen === 'dark' || chosen === 'light') document.documentElement.dataset.theme = chosen;
    else delete document.documentElement.dataset.theme;
  }

  function currentTheme() {
    const chosen = document.documentElement.dataset.theme;
    if (chosen) return chosen;
    return window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
  }

  function switchTheme() {
    localStorage.setItem('pc.theme', currentTheme() === 'dark' ? 'light' : 'dark');
    render().catch(failed);
  }

  function route() {
    const hash = location.hash.replace(/^#/, '').split('?')[0];
    const isDemo = hash === 'demo' || hash.startsWith('demo/');
    const rest = (isDemo ? hash.slice(4) : hash).replace(/^\//, '');
    if (rest === 'login') return { isDemo, page: 'login' };
    return { isDemo, page: PAGES.includes(rest) ? rest : 'overview' };
  }

  function href(page) { return (demo ? '#demo/' : '#/') + page; }

  async function render() {
    const { isDemo, page } = route();
    demo = isDemo;
    applyTheme();
    document.documentElement.lang = lang === 'zh' ? 'zh-CN' : 'en';
    if (page === 'login' || (!demo && !session.token)) return renderLogin();
    if (!session.me) {
      try {
        session.me = await api('GET', '/v1/me');
      } catch (error) {
        if (error.status !== 401) renderLogin(error.message);
        return;
      }
      if (!session.me.isAdmin) {
        clearSession();
        return renderLogin(t('notAdmin'));
      }
    }
    renderShell(page);
  }

  function switchLanguage() {
    lang = lang === 'zh' ? 'en' : 'zh';
    localStorage.setItem('pc.lang', lang);
    render();
  }

  // ------------------------------------------------------------------ login

  function renderLogin(message) {
    const error = h('div', { class: 'form-error', role: 'alert' }, message || '');
    const username = h('input', { id: 'username', name: 'username', autocomplete: 'username', required: true, autofocus: true });
    const password = h('input', { id: 'password', name: 'password', type: 'password', autocomplete: 'current-password', required: true });
    const submit = h('button', { class: 'btn primary block', type: 'submit' }, t('signIn'));
    const form = h('form', { novalidate: true },
      h('div', { class: 'field' }, h('label', { for: 'username' }, t('username')), username),
      h('div', { class: 'field' }, h('label', { for: 'password' }, t('password')), password),
      error, submit);
    form.addEventListener('submit', async (event) => {
      event.preventDefault();
      if (demo) { location.hash = '#demo/overview'; return; }
      submit.disabled = true;
      submit.textContent = t('signingIn');
      error.textContent = '';
      try {
        const signedIn = await api('POST', '/v1/auth/login', { username: username.value.trim(), password: password.value });
        password.value = '';
        if (!signedIn.user.isAdmin) {
          session.token = signedIn.token;
          await api('POST', '/v1/auth/logout').catch(() => null);
          clearSession();
          error.textContent = t('notAdmin');
        } else {
          session.token = signedIn.token;
          session.me = signedIn.user;
          sessionStorage.setItem('pc.token', signedIn.token);
          location.hash = '#/overview';
          render();
          return;
        }
      } catch (failure) {
        error.textContent = failure.status === 401 ? t('badLogin') : failure.status === 429 ? t('tooMany') : failure.message;
      }
      submit.disabled = false;
      submit.textContent = t('signIn');
    });
    const card = h('div', { class: 'login-card' },
      brand(t('console')), h('h1', null, t('signInTitle')), form,
      h('p', { class: 'login-note' }, t('loginNote')),
      h('div', { class: 'login-note' }, h('button', { class: 'btn ghost small', type: 'button', title: t('switchLang'), 'aria-label': t('switchLang'), onclick: switchLanguage }, icon('globe', 14), t('langCode'))));
    $app.replaceChildren(h('div', { class: 'login' }, card));
  }

  // ------------------------------------------------------------------ shell

  const NAV_ICONS = { overview: 'overview', accounts: 'accounts', channels: 'channels', nodes: 'nodes', edges: 'edges', settings: 'settings', audit: 'audit' };

  function renderShell(page) {
    const nav = h('nav', { class: 'nav' }, PAGES.map((name) => h('a', {
      href: href(name), class: name === page ? 'active' : '', 'aria-current': name === page ? 'page' : null,
    }, icon(NAV_ICONS[name]), h('span', { class: 'label' }, t(name)))));
    const me = session.me || {};
    const signOut = h('button', { class: 'btn ghost small', type: 'button', title: t('signOut'), onclick: async () => {
      if (!demo) await api('POST', '/v1/auth/logout').catch(() => null);
      clearSession();
      location.hash = demo ? '#demo/login' : '#/';
      renderLogin();
    } }, icon('logout', 16), h('span', { class: 'label' }, t('signOut')));
    const sidebar = h('aside', { class: 'sidebar' },
      brand(t('console')), nav,
      h('div', { class: 'sidebar-foot' },
        h('div', { class: 'me' }, h('div', { class: 'avatar' }, (me.username || '?').slice(0, 1).toUpperCase()),
          h('div', { class: 'who' }, h('b', null, me.username || ''), h('span', null, t('administrator')))),
        signOut));
    const main = h('main', { class: 'main' });
    $app.replaceChildren(h('div', { class: 'app' }, sidebar, main));
    PAGE_VIEWS[page](main).catch(failed);
  }

  function topbar(main, page, ...actions) {
    main.replaceChildren(h('div', { class: 'topbar' },
      h('div', null, h('h1', null, t(page)), h('p', null, t(page + 'Sub'))),
      h('div', { class: 'actions' },
        demo ? h('span', { class: 'chip demo' }, t('demo')) : null,
        actions,
        h('button', { class: 'btn small', type: 'button', title: t('switchTheme'), 'aria-label': t('switchTheme'), onclick: switchTheme }, icon(currentTheme() === 'dark' ? 'sun' : 'moon', 15)),
        h('button', { class: 'btn small', type: 'button', title: t('switchLang'), 'aria-label': t('switchLang'), onclick: switchLanguage }, icon('globe', 15), t('langCode')))));
  }

  function loading(main) {
    const skeleton = h('div', { class: 'grid stats' }, h('div', { class: 'skeleton' }), h('div', { class: 'skeleton' }), h('div', { class: 'skeleton' }));
    main.append(skeleton);
    return skeleton;
  }

  function card(title, iconName, ...children) {
    return h('section', { class: 'card' }, h('h2', null, icon(iconName, 16), title), children);
  }

  function tableCard(title, iconName, headers, rows, emptyText, action) {
    const body = rows.length
      ? h('div', { class: 'table-scroll' }, h('table', null,
        h('thead', null, h('tr', null, headers.map((header) => h('th', null, header)))),
        h('tbody', null, rows)))
      : h('div', { class: 'empty' }, emptyText);
    return h('section', { class: 'card table-card' },
      h('div', { class: 'table-head' }, h('h2', null, icon(iconName, 16), title), action || null), body);
  }

  // ------------------------------------------------------------------ dialogs

  function modal(build, danger) {
    return new Promise((resolve) => {
      const close = (value) => { backdrop.remove(); document.removeEventListener('keydown', onKey); resolve(value); };
      const onKey = (event) => { if (event.key === 'Escape') close(false); };
      const box = h('div', { class: 'modal' + (danger ? ' danger' : ''), role: 'dialog', 'aria-modal': 'true' });
      const backdrop = h('div', { class: 'backdrop', onclick: (event) => { if (event.target === backdrop) close(false); } }, box);
      build(box, close);
      document.addEventListener('keydown', onKey);
      document.body.append(backdrop);
      const focus = box.querySelector('input, button.primary, button.danger');
      if (focus) focus.focus();
    });
  }

  function confirmDialog(title, body, danger) {
    return modal((box, close) => append(box, [
      h('h3', null, icon(danger ? 'alert' : 'info', 20), title),
      h('p', null, body),
      h('div', { class: 'buttons' },
        h('button', { class: 'btn', type: 'button', onclick: () => close(false) }, t('cancel')),
        h('button', { class: 'btn ' + (danger ? 'danger solid' : 'primary'), type: 'button', onclick: () => close(true) }, t('confirm'))),
    ]), danger);
  }

  // ------------------------------------------------------------------ pages

  function stat({ label, glyph, value, small, sub, ratio, tone, valueClass }) {
    const bar = h('i');
    bar.style.width = Math.round(Math.max(0, Math.min(1, ratio || 0)) * 100) + '%';
    return h('section', { class: 'card stat' },
      h('div', { class: 'glyph' }, icon(glyph, 20)),
      h('div', { class: 'label' }, label),
      h('div', { class: 'value ' + (valueClass || '') }, value, small ? h('small', null, small) : null),
      h('div', { class: 'meter ' + (tone || '') }, bar),
      h('div', { class: 'sub' }, sub));
  }

  async function overviewPage(main) {
    topbar(main, 'overview');
    const skeleton = loading(main);
    const [overview, edges, audit] = await Promise.all([
      api('GET', '/v1/admin/overview'), api('GET', '/v1/admin/edges'), api('GET', '/v1/admin/audit?limit=7'),
    ]);
    skeleton.remove();
    const settings = overview.settings;
    const accounts = overview.accounts;
    const relayOn = settings.dataRelayEnabled;
    const relaySub = !relayOn ? t('relayOffSub') : settings.dataRelayOpenToAll ? t('relayOpenSub') : t('relayAllowedSub', { n: accounts.dataRelayAllowed });
    main.append(h('div', { class: 'grid stats' },
      stat({ label: t('statAccounts'), glyph: 'accounts', value: accounts.total, sub: t('statAccountsSub', { admins: accounts.admins, disabled: accounts.disabled, devices: overview.clients }), ratio: accounts.total ? (accounts.total - accounts.disabled) / accounts.total : 0, tone: 'good' }),
      stat({ label: t('statNodes'), glyph: 'nodes', value: overview.nodes.online, small: '/ ' + overview.nodes.total, sub: t('statNodesSub', { shares: overview.shares }), ratio: overview.nodes.total ? overview.nodes.online / overview.nodes.total : 0, tone: 'good' }),
      stat({ label: t('statDevices'), glyph: 'activity', value: overview.clientsActive ?? 0, small: '/ ' + overview.clients, sub: t('statDevicesSub'), ratio: overview.clients ? (overview.clientsActive ?? 0) / overview.clients : 0, tone: 'info' }),
      stat({ label: t('statEdges'), glyph: 'edges', value: overview.edges.online, small: '/ ' + overview.edges.enabled, sub: t('statEdgesSub', { enabled: overview.edges.enabled }), ratio: overview.edges.enabled ? overview.edges.online / overview.edges.enabled : 0, tone: 'info' }),
      stat({ label: t('statRelay'), glyph: 'relay', value: relayOn ? t('on') : t('off'), valueClass: relayOn ? 'on' : 'off', sub: relaySub, ratio: relayOn ? (settings.dataRelayOpenToAll ? 1 : accounts.total ? accounts.dataRelayAllowed / accounts.total : 0) : 0 }),
    ));

    const relayRows = [];
    for (const [tier, list] of [['signal', overview.relays.signal], ['data', overview.relays.data]]) {
      for (const relay of list) {
        relayRows.push(h('div', { class: 'list-row' },
          pill(t(tier), tier === 'data' ? 'accent' : 'info'),
          h('div', { class: 'grow' }, h('div', { class: 'title' }, relay.name, relay.region ? h('span', { class: 'tag' }, relay.region) : null),
            h('div', { class: 'meta mono' }, relay.url))));
      }
    }
    const activity = audit.map((entry) => h('div', { class: 'list-row' },
      h('div', { class: 'grow' }, h('div', { class: 'title' }, h('span', { class: 'action-tag' }, entry.action)),
        h('div', { class: 'meta' }, (entry.actorName || entry.actor || t('localCommand')) + ' · ' + ago(entry.at)))));
    main.append(h('div', { class: 'grid split' },
      card(t('relayDirectory'), 'globe', relayRows.length ? h('div', { class: 'list' }, relayRows) : h('div', { class: 'empty' }, t('noRelays'))),
      card(t('recentActivity'), 'activity', activity.length ? h('div', { class: 'list' }, activity) : h('div', { class: 'empty' }, t('nothingYet')))));

    const local = overview.localRelays || { clients: [] };
    const localLive = Boolean(local.reportedAt && now() - local.reportedAt <= 45);
    const relayLines = [
      relayLine(t('thisServer'), null, localLive ? pill(t('online'), 'good') : pill(t('notReported'), ''),
        localLive ? local.clients : [], localLive ? local.startedAt : null, null, local.reportedAt),
      ...edges.filter((edge) => edge.relays.length).slice(0, 6).map((edge) => {
        const live = edge.enabled && edge.online;
        return relayLine(edge.name, edge.region, edgePill(edge), live ? edge.clients || [] : [],
          live ? edge.startedAt : null, live ? edge.controlRttMs : null, edge.lastSeenAt);
      }),
    ];
    const posture = [
      ['lock', t('secE2e')],
      ['globe', t('secAddrs')],
      ['accounts', t('secRegistration', { state: settings.registration === 'open' ? t('open') : t('closed') })],
      ['alert', t('secRemote')],
      ['shield', t('secLock')],
    ].map(([glyph, text]) => h('div', { class: 'list-row' }, icon(glyph, 17), h('div', { class: 'grow' }, text)));
    main.append(h('div', { class: 'grid split' },
      card(t('security'), 'shield', h('div', { class: 'list' }, posture)),
      card(t('liveRelays'), 'relay', h('div', { class: 'list' }, relayLines))));
  }

  // "signal 14 clients · data 3 clients" for a relay's live figures.
  function clientSummary(clients) {
    return (clients || []).map((entry) => t(entry.tier) + ' ' + t('clientsNow', { n: entry.clients })).join(' · ');
  }

  function relayLine(name, region, state, clients, startedAt, rttMs, reportedAt) {
    const facts = [clientSummary(clients)];
    if (startedAt) facts.push(t('upFor', { d: duration(now() - startedAt) }));
    if (rttMs !== null && rttMs !== undefined) facts.push(t('rttTo', { n: rttMs }));
    return h('div', { class: 'list-row' },
      state,
      h('div', { class: 'grow' },
        h('div', { class: 'title' }, name, region ? h('span', { class: 'tag' }, region) : null),
        h('div', { class: 'meta' }, facts.filter(Boolean).join(' · ') || '—')),
      h('div', { class: 'meta' }, reportedAt ? age(reportedAt) : '—'));
  }

  function edgePill(edge) {
    if (!edge.enabled) return pill(t('disabled'), 'bad');
    if (!edge.relays.length) return pill(t('invited'), 'warn');
    return edge.online ? pill(t('online'), 'good') : pill(t('offline'), '');
  }

  // A <select> whose options are [value, label] pairs; server data only ever
  // goes in as option text.
  function select(options, current, label, onChange) {
    const element = h('select', { class: 'select', 'aria-label': label },
      options.map(([value, text]) => h('option', { value, selected: value === current }, text)));
    element.addEventListener('change', () => onChange(element.value));
    return element;
  }

  async function accountsPage(main) {
    topbar(main, 'accounts');
    const skeleton = loading(main);
    const [users, channels] = await Promise.all([api('GET', '/v1/admin/users'), api('GET', '/v1/admin/channels')]);
    skeleton.remove();
    const patch = async (user, change, question) => {
      if (question && !(await confirmDialog(question.title, question.body, question.danger))) return;
      try {
        await api('PATCH', '/v1/admin/users/' + encodeURIComponent(user.id), change);
        toast(t('saved'));
        accountsPage(main).catch(failed);
      } catch (error) { failed(error); }
    };
    const channelOptions = [['', t('noChannel')], ...channels.map((channel) => [channel.name, channel.name])];
    const modeOptions = [['inherit', t('modeInherit')], ['on', t('modeOn')], ['off', t('modeOff')]];
    const rows = users.map((user) => h('tr', null,
      h('td', { class: 'name' }, user.username),
      h('td', null, user.isAdmin ? pill(t('admin'), 'accent plain') : h('span', { class: 'dim' }, t('member'))),
      h('td', null, user.disabled ? pill(t('disabled'), 'bad') : pill(t('active'), 'good')),
      h('td', null, select(channelOptions, user.channel || '', t('channel'),
        (value) => patch(user, { channel: value || null }))),
      h('td', { class: 'nowrap' },
        select(modeOptions, user.dataRelayMode || (user.dataRelayAllowed ? 'on' : 'inherit'), t('relaySetting'),
          (value) => patch(user, { dataRelayMode: value })),
        (user.dataRelayMode || 'inherit') === 'inherit' && user.channel
          ? h('span', { class: 'inline-hint' + (user.dataRelayAllowed ? ' on' : '') }, user.dataRelayAllowed ? t('channelGrants') : t('channelDenies'))
          : null),
      h('td', { class: 'dim' }, when(user.createdAt)),
      h('td', { class: 'actions' }, h('div', { class: 'row-actions' },
        h('button', { class: 'btn small', type: 'button', onclick: () => patch(user, { isAdmin: !user.isAdmin }, {
          title: t(user.isAdmin ? 'revokeTitle' : 'grantTitle', { name: user.username }), body: t('adminBody'), danger: user.isAdmin,
        }) }, user.isAdmin ? t('removeAdmin') : t('makeAdmin')),
        h('button', { class: 'btn small' + (user.disabled ? '' : ' danger'), type: 'button', onclick: () => patch(user, { disabled: !user.disabled }, {
          title: t(user.disabled ? 'enableTitle' : 'disableTitle', { name: user.username }),
          body: t(user.disabled ? 'enableBody' : 'disableBody'), danger: !user.disabled,
        }) }, user.disabled ? t('enable') : t('disable'))))));
    main.append(tableCard(t('accounts') + ' · ' + users.length, 'accounts',
      [t('username'), t('role'), t('status'), t('channel'), t('relaySetting'), t('created'), t('actions')], rows, t('noAccounts')));
  }

  // The channel whose invite codes the Channels page shows.
  let shownChannel = null;

  async function channelsPage(main) {
    const add = h('button', { class: 'btn primary', type: 'button', onclick: () => newChannel(main) }, icon('plus', 16), t('newChannel'));
    topbar(main, 'channels', add);
    const skeleton = loading(main);
    const [channels, settings] = await Promise.all([api('GET', '/v1/admin/channels'), api('GET', '/v1/admin/settings')]);
    if (!channels.some((channel) => channel.id === shownChannel)) shownChannel = channels.length ? channels[0].id : null;
    const shown = channels.find((channel) => channel.id === shownChannel);
    const invites = shown ? await api('GET', '/v1/admin/channels/' + encodeURIComponent(shown.id) + '/invites') : [];
    skeleton.remove();
    const change = async (channel, patch, question) => {
      if (question && !(await confirmDialog(question.title, question.body, question.danger))) return;
      try {
        await api('PATCH', '/v1/admin/channels/' + encodeURIComponent(channel.id), patch);
        toast(t('saved'));
        channelsPage(main).catch(failed);
      } catch (error) { failed(error); }
    };
    const onOff = (on, kind) => on ? pill(t('on'), kind) : pill(t('off'), '');
    const rows = channels.map((channel) => h('tr', { class: channel.id === shownChannel ? 'selected' : '' },
      h('td', { class: 'name' },
        h('button', { class: 'link', type: 'button', title: t('codes'), onclick: () => { shownChannel = channel.id; channelsPage(main).catch(failed); } }, channel.name),
        channel.note ? h('div', { class: 'note' }, channel.note) : null),
      h('td', null, channel.disabled ? pill(t('disabled'), 'bad') : pill(t('enabled'), 'good')),
      h('td', null, onOff(channel.signupEnabled && !channel.disabled, 'good')),
      h('td', null, onOff(channel.dataRelay && !channel.disabled, 'accent')),
      h('td', { class: 'num' }, channel.maxAccounts === null ? String(channel.accounts) : channel.accounts + ' / ' + channel.maxAccounts),
      h('td', { class: 'num' }, channel.activeInvites ? h('span', { class: 'count-on' }, String(channel.activeInvites)) : h('span', { class: 'dim' }, '0')),
      h('td', { class: 'actions' }, h('div', { class: 'row-actions' },
        h('button', { class: 'btn small', type: 'button', onclick: () => change(channel, { dataRelay: !channel.dataRelay }, channel.dataRelay
          ? { title: t('channelRelayOffTitle', { name: channel.name }), body: t('channelRelayOffBody'), danger: true }
          : { title: t('channelRelayOnTitle', { name: channel.name }), body: t('channelRelayOnBody'), danger: false }) },
        icon('relay', 14), channel.dataRelay ? t('relayOffButton') : t('relayOnButton')),
        h('button', { class: 'btn small', type: 'button', onclick: () => change(channel, { signupEnabled: !channel.signupEnabled }) },
          channel.signupEnabled ? t('signupOffButton') : t('signupOnButton')),
        h('button', { class: 'btn small', type: 'button', onclick: () => newCode(main, channel) }, icon('key', 14), t('newCode')),
        h('button', { class: 'btn small' + (channel.disabled ? '' : ' danger'), type: 'button', onclick: () => change(channel, { disabled: !channel.disabled }, channel.disabled
          ? { title: t('enableChannelTitle', { name: channel.name }), body: t('enableChannelBody'), danger: false }
          : { title: t('disableChannelTitle', { name: channel.name }), body: t('disableChannelBody'), danger: true }) },
        icon('power', 14), channel.disabled ? t('enable') : t('disable'))))));
    main.append(tableCard(t('channels') + ' · ' + channels.length, 'channels',
      [t('channel'), t('status'), t('signup'), t('relaySetting'), t('accounts'), t('codes'), t('actions')], rows, t('noChannels')));

    if (shown) {
      const stateKind = { active: 'good', used_up: '', expired: 'warn', revoked: 'bad' };
      const stateLabel = { active: t('active_'), used_up: t('used_up'), expired: t('expired'), revoked: t('revoked') };
      const inviteRows = invites.map((invite) => h('tr', null,
        h('td', { class: 'mono dim' }, 'ci_…' + invite.id.slice(-8)),
        h('td', null, pill(stateLabel[invite.state] || invite.state, stateKind[invite.state] || '')),
        h('td', { class: 'num' }, invite.uses + ' / ' + (invite.maxUses === null ? t('unlimited') : invite.maxUses)),
        h('td', { class: 'dim' }, invite.expiresAt === null ? t('untilRevoked') : when(invite.expiresAt)),
        h('td', { class: 'dim' }, when(invite.createdAt)),
        h('td', { class: 'actions' }, invite.state === 'active' ? h('button', { class: 'btn small danger', type: 'button', onclick: async () => {
          if (!(await confirmDialog(t('revokeCodeTitle'), t('revokeCodeBody'), true))) return;
          try {
            await api('DELETE', '/v1/admin/invites/' + encodeURIComponent(invite.id));
            toast(t('saved'));
            channelsPage(main).catch(failed);
          } catch (error) { failed(error); }
        } }, icon('trash', 14), t('revoke')) : null)));
      main.append(tableCard(t('inviteCodes', { name: shown.name }), 'key',
        [t('invite'), t('state'), t('used'), t('expires'), t('created'), t('actions')], inviteRows, t('noCodes'),
        h('button', { class: 'btn small', type: 'button', onclick: () => newCode(main, shown) }, icon('plus', 14), t('newCode'))));
    }
    main.append(h('div', { class: 'callout' }, icon('info', 17),
      h('div', null, settings.registration === 'open' ? t('channelsNoteOpen') : t('channelsNoteClosed'))));
  }

  // A small form in a dialog; resolves with what `submit` returned, or null.
  function formDialog(title, body, iconName, fields, submitLabel, submit) {
    return modal((box, close) => {
      const inputs = fields.map(([id, label, extra]) => h('input', { id, maxlength: 64, autocomplete: 'off', spellcheck: 'false', ...(extra || {}) }));
      const error = h('div', { class: 'form-error' });
      const form = h('form', { novalidate: true },
        fields.map(([id, label], index) => h('div', { class: 'field' }, h('label', { for: id }, label), inputs[index])),
        error,
        h('div', { class: 'buttons' },
          h('button', { class: 'btn', type: 'button', onclick: () => close(null) }, t('cancel')),
          h('button', { class: 'btn primary', type: 'submit' }, icon(iconName, 15), submitLabel)));
      form.addEventListener('submit', async (event) => {
        event.preventDefault();
        try { close(await submit(inputs.map((input) => input.value.trim()))); } catch (failure) { error.textContent = failure.message; }
      });
      append(box, [h('h3', null, icon(iconName, 20), title), h('p', null, body), form]);
    });
  }

  // Empty means none; anything else must be a whole number.
  function limit(text) {
    if (text === '') return null;
    if (!/^[0-9]+$/.test(text)) throw new Error(t('wholeNumbers'));
    return Number(text);
  }

  async function newChannel(main) {
    const created = await formDialog(t('newChannelTitle'), t('newChannelBody'), 'channels', [
      ['channel-name', t('channelName'), { placeholder: 'early-access', maxlength: 32 }],
      ['channel-note', t('noteOptional'), { maxlength: 200 }],
      ['channel-max', t('maxAccounts'), { inputmode: 'numeric', placeholder: '50' }],
    ], t('create'), ([name, note, max]) => api('POST', '/v1/admin/channels', { name, note: note || null, maxAccounts: limit(max) }));
    if (!created) return;
    shownChannel = created.id;
    toast(t('saved'));
    channelsPage(main).catch(failed);
  }

  async function newCode(main, channel) {
    const created = await formDialog(t('newCodeTitle', { name: channel.name }), t('newCodeBody'), 'key', [
      ['code-uses', t('maxUses'), { inputmode: 'numeric', placeholder: '10' }],
      ['code-days', t('validDays'), { inputmode: 'numeric', placeholder: '30' }],
    ], t('createCode'), ([uses, days]) => api('POST', '/v1/admin/channels/' + encodeURIComponent(channel.id) + '/invites', { maxUses: limit(uses), validDays: limit(days) }));
    if (!created) return;
    shownChannel = channel.id;
    await showCode(channel.name, created.code);
    channelsPage(main).catch(failed);
  }

  function showCode(name, code) {
    return modal((box, close) => {
      const copy = h('button', { class: 'btn small', type: 'button', onclick: async () => {
        try { await navigator.clipboard.writeText(code); toast(t('copied')); } catch (error) { failed(error); }
      } }, icon('copy', 14), t('copy'));
      append(box, [
        h('h3', null, icon('key', 20), t('codeTitle', { name })),
        h('p', null, t('codeBody')),
        h('div', { class: 'token code' }, h('span', null, code), copy),
        h('div', { class: 'hint' }, t('codeHint')),
        h('div', { class: 'buttons' }, h('button', { class: 'btn primary', type: 'button', onclick: () => close(true) }, t('done'))),
      ]);
    });
  }

  async function nodesPage(main) {
    topbar(main, 'nodes');
    const skeleton = loading(main);
    const nodes = await api('GET', '/v1/admin/nodes');
    skeleton.remove();
    const rows = nodes.map((node) => h('tr', null,
      h('td', { class: 'name' }, node.name, h('div', { class: 'dim mono' }, node.platform || '')),
      h('td', null, node.ownerName),
      h('td', null, node.online ? pill(t('online'), 'good') : pill(t('offline'), '')),
      h('td', { class: 'dim' }, ago(node.lastSeenAt)),
      h('td', null, node.services.map((service) => h('span', { class: 'tag', title: service.name }, service.id)))));
    main.append(tableCard(t('nodes') + ' · ' + nodes.length, 'nodes',
      [t('node'), t('owner'), t('status'), t('lastSync'), t('services')], rows, t('noNodes')));
  }

  async function edgesPage(main) {
    const invite = h('button', { class: 'btn primary', type: 'button', onclick: () => inviteEdge(main) }, icon('plus', 16), t('inviteEdge'));
    topbar(main, 'edges', invite);
    const skeleton = loading(main);
    const edges = await api('GET', '/v1/admin/edges');
    skeleton.remove();
    const act = async (edge, run) => {
      try { await run(); toast(t('saved')); edgesPage(main).catch(failed); } catch (error) { failed(error); }
    };
    const rows = edges.map((edge) => {
      const live = edge.enabled && edge.online;
      // The number on a relay tag: clients connected to it now.
      const count = (tier) => {
        const entry = live ? (edge.clients || []).find((item) => item.tier === tier) : null;
        return entry ? ' · ' + entry.clients : '';
      };
      return h('tr', null,
      h('td', { class: 'name nowrap' }, edge.name, edge.relays.length ? h('div', { class: 'dim mono' }, edge.relays[0].url.replace(/^https?:\/\//, '').replace(/\/$/, '')) : null),
      h('td', null, edge.region ? h('span', { class: 'tag' }, edge.region) : '—'),
      h('td', null, edgePill(edge)),
      h('td', { class: 'nowrap' }, edge.relays.length ? h('span', { class: 'pills' }, edge.relays.map((relay) => pill(t(relay.tier) + count(relay.tier), relay.tier === 'data' ? 'accent plain' : 'info plain'))) : '—'),
      h('td', { class: 'dim nowrap' }, edge.lastSeenAt ? age(edge.lastSeenAt) : '—'),
      h('td', { class: 'dim nowrap' }, live && edge.startedAt ? duration(now() - edge.startedAt) : '—'),
      h('td', { class: 'num nowrap' }, live && edge.controlRttMs !== null && edge.controlRttMs !== undefined ? edge.controlRttMs + ' ms' : h('span', { class: 'dim' }, '—')),
      h('td', { class: 'mono dim' }, edge.version || '—'),
      h('td', { class: 'actions' }, h('div', { class: 'row-actions' },
        h('button', { class: 'btn small', type: 'button', onclick: () => act(edge, () => api('PATCH', '/v1/admin/edges/' + encodeURIComponent(edge.id), { enabled: !edge.enabled })) },
          icon('power', 14), edge.enabled ? t('disable') : t('enable')),
        h('button', { class: 'btn small danger', type: 'button', onclick: async () => {
          if (await confirmDialog(t('removeTitle', { name: edge.name }), t('removeBody'), true)) {
            act(edge, () => api('DELETE', '/v1/admin/edges/' + encodeURIComponent(edge.id)));
          }
        } }, icon('trash', 14), t('remove')))));
    });
    main.append(tableCard(t('edges') + ' · ' + edges.length, 'edges',
      [t('edge'), t('region'), t('status'), t('relaysClients'), t('heartbeat'), t('uptime'), t('rtt'), t('version'), t('actions')], rows, t('noEdges')));
    main.append(h('div', { class: 'callout' }, icon('info', 17), h('div', null, t('edgesNote'))));
    // Demo only: show the token dialog straight away (for screenshots).
    if (demo && new URLSearchParams(location.hash.split('?')[1] || '').has('token')) {
      showToken(main, 'south-2', 'pcj_DEMO-not-a-real-token-q8sXo4dZbN9uL5eWfGaT');
    }
  }

  async function inviteEdge(main) {
    const reply = await modal((box, close) => {
      const name = h('input', { id: 'edge-name', placeholder: 'east-1', maxlength: 32, autocomplete: 'off', spellcheck: 'false' });
      const region = h('input', { id: 'edge-region', placeholder: 'east', maxlength: 32, autocomplete: 'off', spellcheck: 'false' });
      const error = h('div', { class: 'form-error' });
      const form = h('form', { novalidate: true },
        h('div', { class: 'field' }, h('label', { for: 'edge-name' }, t('name')), name),
        h('div', { class: 'field' }, h('label', { for: 'edge-region' }, t('regionOptional')), region),
        error,
        h('div', { class: 'buttons' },
          h('button', { class: 'btn', type: 'button', onclick: () => close(null) }, t('cancel')),
          h('button', { class: 'btn primary', type: 'submit' }, icon('key', 15), t('createToken'))));
      form.addEventListener('submit', async (event) => {
        event.preventDefault();
        try {
          const created = await api('POST', '/v1/admin/edges', { name: name.value.trim(), region: region.value.trim() || null });
          close({ name: name.value.trim(), token: created.joinToken });
        } catch (failure) { error.textContent = failure.message; }
      });
      append(box, [h('h3', null, icon('edges', 20), t('inviteTitle')), h('p', null, t('inviteBody')), form]);
    });
    if (!reply) return;
    await showToken(main, reply.name, reply.token);
    edgesPage(main).catch(failed);
  }

  function showToken(main, name, token) {
    const reply = { name, token };
    return modal((box, close) => {
      const copy = h('button', { class: 'btn small', type: 'button', onclick: async () => {
        try { await navigator.clipboard.writeText(reply.token); toast(t('copied')); } catch (error) { failed(error); }
      } }, icon('copy', 14), t('copy'));
      append(box, [
        h('h3', null, icon('key', 20), t('tokenTitle', { name: reply.name })),
        h('p', null, t('tokenBody')),
        h('div', { class: 'token' }, h('span', null, reply.token), copy),
        h('div', { class: 'hint' }, t('handOver')),
        h('pre', { class: 'cmd' }, 'read -rs PALVENI_EDGE_JOIN_TOKEN && export PALVENI_EDGE_JOIN_TOKEN\npalveni-connect relay --edge-config edge.toml'),
        h('div', { class: 'hint' }, t('composeNote')),
        h('pre', { class: 'cmd' }, 'docker compose --profile edge up -d edge'),
        h('div', { class: 'buttons' }, h('button', { class: 'btn primary', type: 'button', onclick: () => close(true) }, t('done'))),
      ]);
    });
  }

  async function settingsPage(main) {
    topbar(main, 'settings');
    const skeleton = loading(main);
    const settings = await api('GET', '/v1/admin/settings');
    skeleton.remove();
    const change = async (patch, question) => {
      if (question && !(await confirmDialog(question.title, question.body, question.danger))) return;
      try { await api('PATCH', '/v1/admin/settings', patch); toast(t('saved')); settingsPage(main).catch(failed); } catch (error) { failed(error); }
    };
    const row = (title, description, on, onToggle) => h('div', { class: 'setting' },
      h('div', { class: 'text' }, h('b', null, title), h('span', null, description)),
      h('button', { class: 'switch', type: 'button', role: 'switch', 'aria-checked': on ? 'true' : 'false', 'aria-label': title, onclick: onToggle }));
    main.append(h('section', { class: 'card' },
      row(t('registrationSetting'), t('registrationDesc'), settings.registration === 'open',
        () => change({ registration: settings.registration === 'open' ? 'closed' : 'open' })),
      row(t('relaySetting'), t('relayDesc'), settings.dataRelayEnabled,
        () => change({ dataRelayEnabled: !settings.dataRelayEnabled }, settings.dataRelayEnabled
          ? { title: t('relayOffTitle'), body: t('relayOffBody'), danger: true }
          : { title: t('relayOnTitle'), body: t('relayOnBody'), danger: false })),
      row(t('openSetting'), t('openDesc'), settings.dataRelayOpenToAll,
        () => change({ dataRelayOpenToAll: !settings.dataRelayOpenToAll }, settings.dataRelayOpenToAll ? null
          : { title: t('openOnTitle'), body: t('openOnBody'), danger: false })),
      webConsoleRow(settings.webConsoleUntil),
      h('div', { class: 'callout' }, icon('info', 17), h('div', null, t('settingsNote'))),
      h('div', { class: 'callout' }, icon('alert', 17), h('div', null, t('webNote')))));
  }

  // Read only: the web console is opened and closed on the server itself.
  function webConsoleRow(until) {
    const left = until ? until - now() : 0;
    const time = until ? new Intl.DateTimeFormat(lang === 'zh' ? 'zh-CN' : 'en-US', { timeStyle: 'short' }).format(new Date(until * 1000)) : '';
    return h('div', { class: 'setting' },
      h('div', { class: 'text' }, h('b', null, t('webSetting')), h('span', null, t('webOpenDesc', { time, left: duration(left) }))),
      pill(t('webOpen'), 'warn'));
  }

  async function auditPage(main) {
    topbar(main, 'audit');
    const skeleton = loading(main);
    const entries = await api('GET', '/v1/admin/audit?limit=200');
    skeleton.remove();
    const rows = entries.map((entry) => h('tr', null,
      h('td', { class: 'dim' }, when(entry.at)),
      h('td', null, entry.actorName || entry.actor || h('span', { class: 'dim' }, t('localCommand'))),
      h('td', null, h('span', { class: 'action-tag' }, entry.action)),
      h('td', { class: 'mono dim' }, entry.detail || '')));
    main.append(tableCard(t('audit'), 'audit', [t('time'), t('actor'), t('action'), t('detail')], rows, t('nothingYet')));
  }

  const PAGE_VIEWS = { overview: overviewPage, accounts: accountsPage, channels: channelsPage, nodes: nodesPage, edges: edgesPage, settings: settingsPage, audit: auditPage };

  window.addEventListener('hashchange', () => { render().catch(failed); });
  render().catch(failed);
})();
