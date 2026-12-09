// Palveni Connect home node: its web page.
//
// Plain JavaScript with no dependencies. Every value from the node is put
// on the page as text (textContent / text nodes), never parsed as HTML.
// Opened over TCP, the session token travels only in the Authorization
// header (no cookies); through a NAS gateway the NAS's own sign-in counts.
// Every request that changes something carries X-Palveni-Request.
(() => {
  'use strict';

  const $app = document.getElementById('app');
  const $toasts = document.getElementById('toasts');
  const SVG_NS = 'http://www.w3.org/2000/svg';
  const PAGES = ['overview', 'services', 'account', 'log', 'settings'];
  // The page may sit under a gateway's prefix: every request is relative.
  const BASE = location.pathname.replace(/[^/]*$/, '');

  // ------------------------------------------------------------------ text

  const STRINGS = {
    en: {
      node: 'Home node',
      langCode: 'EN',
      switchLang: 'Switch to Chinese',
      switchTheme: 'Switch between dark and light',
      demo: 'Demo data',
      overview: 'Overview',
      services: 'Services',
      account: 'Account',
      log: 'Log',
      settings: 'Settings',
      overviewSub: 'Whether apps can reach this node, and how.',
      servicesSub: 'What your apps, and the people you share with, can open through this node. They see these names.',
      accountSub: 'The account this node belongs to.',
      logSub: 'The node’s latest log lines.',
      settingsSub: 'This page, its password, and what only this machine can change.',
      signInTitle: 'Sign in to the node',
      setupTitle: 'Set this page’s password',
      setupNote: 'Enter the one-time setup code: run paln on the node (Web page), or palveni-node web setup-code; a container prints one in its log when it starts.',
      loginNote: 'This page answers on this machine and the home network only. It is never reachable through a tunnel or a relay.',
      setupCode: 'Setup code',
      password: 'Password',
      newPassword: 'New password (at least 10 characters)',
      currentPassword: 'Current password',
      remember: 'Keep me signed in on this browser for a week',
      signIn: 'Sign in',
      setPassword: 'Set password and sign in',
      signOut: 'Sign out',
      wrong: 'Wrong password or code.',
      tooMany: 'Too many attempts. Try again in 15 minutes.',
      sessionEnded: 'Your session ended. Please sign in again.',
      notAdmin: 'Only the NAS’s administrators manage the node.',
      state: 'State',
      online: 'Online',
      connecting: 'Connecting',
      waiting: 'Waiting to join',
      refused: 'Refused by the control server',
      syncedAgo: 'synced {ago}',
      accountCard: 'Account',
      notJoined: 'Not joined',
      tunnels: 'Tunnels',
      tunnelsSub: 'apps connected now',
      servicesCard: 'Services',
      servicesCardSub: 'offered to your apps',
      lock: 'Node lock',
      locked: '{n} key(s)',
      unlocked: 'Off',
      lockWindow: 'your app can lock it for {d}',
      relays: 'Relays · round trip',
      relayCol: 'Relay',
      rttCol: 'Round trip',
      viaNas: 'signed in through the NAS',
      administrator: 'Administrator',
      passwordSignIn: 'signed in with the page password',
      home: 'home',
      noRelays: 'No relays yet: the node learns them when it syncs with the control server.',
      network: 'Network · shown on this machine only',
      udp4: 'UDP over IPv4',
      udp6: 'UDP over IPv6',
      direct: 'Direct connections',
      directEasy: 'Likely',
      directHard: 'Hard (strict NAT)',
      notMeasured: 'Not measured yet',
      yes: 'Yes',
      no: 'No',
      control: 'Control server',
      dataDir: 'Data directory',
      version: 'Version',
      checkUpdate: 'Check',
      updateNow: 'Update to v{v}',
      downloadPkg: 'Download v{v}',
      upToDate: 'Up to date (v{v}).',
      updateConfirmTitle: 'Update to v{v}?',
      updateConfirmBody: 'Downloads the release package, verifies SHA256SUMS, replaces the binary and restarts the node.',
      updatingToast: 'Downloading and verifying v{v}…',
      updatedToast: 'Updated to v{v}; restarting node…',
      nodeKey: 'Node key',
      secTitle: 'Security',
      secE2e: 'Tunnels are end-to-end encrypted between your apps and this node.',
      secOnly: 'The node forwards to the services listed here and nowhere else.',
      secPage: 'This page is only on this machine and the home network; it never answers a tunnel.',
      secLock: 'The node lock can only be changed on this machine (paln or the command line), or by a request signed with a lock key.',
      name: 'Name',
      kind: 'Kind',
      target: 'Target',
      from: 'From',
      fromConfig: 'node.toml',
      fromAdded: 'added',
      shadowed: 'shadowed by node.toml',
      add: 'Add service',
      find: 'Find on this machine',
      rename: 'Rename',
      edit: 'Target',
      remove: 'Remove',
      noServices: 'No services yet. Add one, or find the common ones on this machine.',
      addTitle: 'Add a service',
      addNote: 'Any name, in any language; apps show it. The node forwards to host:port and nowhere else.',
      kindAuto: 'Guess from the port',
      targetHint: 'host:port, e.g. 127.0.0.1:4533',
      renameTitle: 'Rename {name}',
      renameNote: 'The id stays, so shares and app settings keep working.',
      editTitle: 'Target and kind of {name}',
      editNote: 'Streams to the old target end.',
      removeTitle: 'Remove {name}?',
      removeBody: 'Apps can no longer open it; streams to it end now. Its id is not given to a new service on its own.',
      inConfig: 'This service is written in node.toml; change it there.',
      foundTitle: 'Services on this machine',
      foundNote: 'Only this machine was looked at, nothing else on the network.',
      foundNone: 'Found no common services on this machine that are not added yet.',
      looking: 'Looking on this machine…',
      added: 'Added. Apps see it within seconds.',
      saved: 'Saved.',
      removed: 'Removed.',
      save: 'Save',
      cancel: 'Cancel',
      confirm: 'Confirm',
      ownedBy: 'This node belongs to {name}.',
      joinedWith: 'Joined {when} {how}.',
      withCode: 'with the code it showed',
      withKey: 'with a one-time key',
      notYours: 'Not your account? Someone entered the code first. Stop the node, delete node.key and node.json in its data directory, and join again.',
      notJoinedYet: 'This node has not joined an account yet.',
      joinHow: 'Show a code and enter it in the app (Settings › Palveni Connect › Add node), or use a one-time key created there.',
      showCode: 'Show the code',
      stopCode: 'Stop',
      enterKey: 'Join with a key',
      key: 'Enrollment key (pck_…)',
      join: 'Join',
      onNetwork: 'On this node’s network, the first 8 are enough',
      anywhere: 'Anywhere else, the full code',
      codeValid: 'Valid for {d}. Whoever enters the full code first gets this node: keep it to yourself.',
      waitingCode: 'Asking the control server for a code…',
      joined: 'Joined the account of {name}.',
      warningsOnly: 'Warnings and errors only',
      nothingLogged: 'Nothing logged yet.',
      pageTitle: 'This page',
      pageGateway: 'Opened through the NAS: its own sign-in, administrators only.',
      pageListening: 'Listening on {where}.',
      pageUntil: 'Open until {when}, then it closes by itself.',
      pageAlways: 'Always open ([web] enabled in node.toml).',
      changePassword: 'Change password',
      passwordChanged: 'Password changed; other sessions ended.',
      localOnly: 'Only on this machine',
      localOnlyBody: 'Changing the node lock, leaving the account and opening or closing this page are done on the node itself (paln, or the palveni-node lock and web commands), not from this page.',
      failed: 'Something went wrong: {message}',
      justNow: 'just now',
      minAgo: '{n} min ago',
      hAgo: '{n} h ago',
      dAgo: '{n} d ago',
      never: 'never',
      dur_s: '{n} s',
      dur_m: '{n} min',
      dur_h: '{h} h {m} min',
      dur_d: '{d} d {h} h',
    },
    zh: {
      node: '家庭节点',
      langCode: '中',
      switchLang: '切换到英文',
      switchTheme: '切换深色和浅色',
      demo: '演示数据',
      overview: '概览',
      services: '服务',
      account: '账号',
      log: '日志',
      settings: '设置',
      overviewSub: 'App 能不能连到这个节点，怎么连的。',
      servicesSub: '你的 App 和被你分享的人能经这个节点打开的服务，他们看到的就是这些名称。',
      accountSub: '这个节点属于哪个账号。',
      logSub: '节点最近的日志。',
      settingsSub: '这个页面、它的密码，以及只能在本机改的东西。',
      signInTitle: '登录节点',
      setupTitle: '设置这个页面的密码',
      setupNote: '输入一次性设置码：在节点上运行 paln（「网页」页）或 palveni-node web setup-code；容器启动时也会在日志里打印一个。',
      loginNote: '这个页面只在本机和家里的局域网里能打开，不会经隧道或中转对外提供。',
      setupCode: '设置码',
      password: '密码',
      newPassword: '新密码（至少 10 个字符）',
      currentPassword: '当前密码',
      remember: '在这个浏览器上保持登录一周',
      signIn: '登录',
      setPassword: '设好密码并登录',
      signOut: '退出',
      wrong: '密码或设置码不对。',
      tooMany: '试的次数太多了，15 分钟后再试。',
      sessionEnded: '登录已过期，请重新登录。',
      notAdmin: '只有 NAS 的管理员能管理节点。',
      state: '状态',
      online: '在线',
      connecting: '连接中',
      waiting: '等待加入',
      refused: '被控制端拒绝',
      syncedAgo: '{ago}同步',
      accountCard: '账号',
      notJoined: '未加入',
      tunnels: '隧道',
      tunnelsSub: '正连着的 App',
      servicesCard: '服务',
      servicesCardSub: '提供给 App 的',
      lock: '节点锁',
      locked: '{n} 把锁密钥',
      unlocked: '未上锁',
      lockWindow: '{d}内 App 可以上锁',
      relays: '中转 · 往返',
      relayCol: '中转',
      rttCol: '往返',
      viaNas: '经 NAS 登录',
      administrator: '管理员',
      passwordSignIn: '用网页密码登录',
      home: '家',
      noRelays: '还没有中转：节点和控制端同步后才知道有哪些。',
      network: '网络 · 只在本机显示',
      udp4: 'IPv4 UDP',
      udp6: 'IPv6 UDP',
      direct: '直连',
      directEasy: '容易',
      directHard: '困难（严格的 NAT）',
      notMeasured: '还没测',
      yes: '可用',
      no: '不可用',
      control: '控制端',
      dataDir: '数据目录',
      version: '版本',
      checkUpdate: '检查更新',
      updateNow: '更新 v{v}',
      downloadPkg: '下载 v{v}',
      upToDate: '已是最新版本（v{v}）。',
      updateConfirmTitle: '更新到 v{v}？',
      updateConfirmBody: '下载发行包并校验 SHA256SUMS，原子替换程序后自动重启节点。',
      updatingToast: '正在下载并校验 v{v}…',
      updatedToast: '已更新到 v{v}，节点正在重启…',
      nodeKey: '节点公钥',
      secTitle: '安全',
      secE2e: '隧道在你的 App 和这个节点之间端到端加密。',
      secOnly: '节点只转发到这里列出的服务，别处一概不去。',
      secPage: '这个页面只在本机和家里的局域网，不会经隧道对外。',
      secLock: '节点锁只能在本机（paln 或命令行）改，或由锁密钥签名的请求改。',
      name: '名称',
      kind: '类型',
      target: '目标',
      from: '来源',
      fromConfig: 'node.toml',
      fromAdded: '命令添加',
      shadowed: '被 node.toml 覆盖',
      add: '添加服务',
      find: '探测本机服务',
      rename: '改名',
      edit: '改目标',
      remove: '删除',
      noServices: '还没有服务。添加一个，或者探测本机的常见服务。',
      addTitle: '添加服务',
      addNote: '名称随意，中文也可以，App 里显示的就是它。节点只转发到这个 主机:端口。',
      kindAuto: '按端口猜',
      targetHint: '主机:端口，例如 127.0.0.1:4533',
      renameTitle: '给「{name}」改名',
      renameNote: 'id 不变，分享和 App 里的设置都照常可用。',
      editTitle: '「{name}」的目标和类型',
      editNote: '正在连旧目标的连接会断开。',
      removeTitle: '删除「{name}」？',
      removeBody: 'App 再也打不开它，正在用它的连接会立即断开。它的 id 不会自动给新服务用。',
      inConfig: '这个服务写在 node.toml 里，请改那个文件。',
      foundTitle: '本机的服务',
      foundNote: '只看了这台机器，没有扫描网络里的其他设备。',
      foundNone: '本机没有找到尚未添加的常见服务。',
      looking: '正在本机查找…',
      added: '已添加，App 几秒内就能看到。',
      saved: '已保存。',
      removed: '已删除。',
      save: '保存',
      cancel: '取消',
      confirm: '确认',
      ownedBy: '这个节点属于 {name}。',
      joinedWith: '{when}{how}加入。',
      withCode: '用节点显示的代码',
      withKey: '用一次性密钥',
      notYours: '不是你的账号？说明有人抢先输入了代码。停掉节点，删除数据目录里的 node.key 和 node.json，再重新加入。',
      notJoinedYet: '这个节点还没加入账号。',
      joinHow: '显示代码后在 App 里输入（设置 › Palveni Connect › 添加节点），或者用在那里生成的一次性密钥。',
      showCode: '显示代码',
      stopCode: '停止',
      enterKey: '用密钥加入',
      key: '加入密钥（pck_…）',
      join: '加入',
      onNetwork: '和节点在同一网络时，输入前 8 位就够了',
      anywhere: '在别处，输入完整代码',
      codeValid: '{d}内有效。谁先输入完整代码，节点就归谁：不要给别人看。',
      waitingCode: '正在向控制端申请代码…',
      joined: '已加入 {name} 的账号。',
      warningsOnly: '只看警告和错误',
      nothingLogged: '还没有日志。',
      pageTitle: '这个页面',
      pageGateway: '经 NAS 打开：用 NAS 自己的登录，只有管理员能进。',
      pageListening: '正在监听 {where}。',
      pageUntil: '开放到 {when}，到点自动关闭。',
      pageAlways: '一直开着（node.toml 里 [web] enabled）。',
      changePassword: '改密码',
      passwordChanged: '密码已改，其他登录都已退出。',
      localOnly: '只能在本机做',
      localOnlyBody: '改节点锁、退出账号、开关这个页面，都要在节点本机做：paln，或 palveni-node lock|web 命令。这个页面里不能做。',
      failed: '出错了：{message}',
      justNow: '刚刚',
      minAgo: '{n} 分钟前',
      hAgo: '{n} 小时前',
      dAgo: '{n} 天前',
      never: '从未',
      dur_s: '{n} 秒',
      dur_m: '{n} 分钟',
      dur_h: '{h} 小时 {m} 分',
      dur_d: '{d} 天 {h} 小时',
    },
  };

  let lang = localStorage.getItem('pn.lang') ||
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

  // Attributes come from this file only; node data goes in as children (text).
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
    services: [['rect', { x: 3, y: 4, width: 18, height: 7, rx: 2.2 }], ['rect', { x: 3, y: 13, width: 18, height: 7, rx: 2.2 }], ['path', { d: 'M7 7.5h.01M7 16.5h.01M11 7.5h6M11 16.5h6' }]],
    account: [['circle', { cx: 12, cy: 8, r: 3.8 }], ['path', { d: 'M4.5 20c.9-3.8 3.8-6 7.5-6s6.6 2.2 7.5 6' }]],
    log: [['path', { d: 'M9 6h11M9 12h11M9 18h11' }], ['path', { d: 'M4.5 6h.01M4.5 12h.01M4.5 18h.01' }]],
    settings: [['path', { d: 'M4 7h9M17.5 7H20M4 17h3M11.5 17H20' }], ['circle', { cx: 15.2, cy: 7, r: 2.3 }], ['circle', { cx: 9.2, cy: 17, r: 2.3 }]],
    logout: [['path', { d: 'M14 4h4a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-4' }], ['path', { d: 'M10 16l-4-4 4-4M6 12h10' }]],
    plus: [['path', { d: 'M12 5v14M5 12h14' }]],
    search: [['circle', { cx: 11, cy: 11, r: 6.5 }], ['path', { d: 'M16 16l4.5 4.5' }]],
    check: [['path', { d: 'M5 12.5l4.2 4.2L19 7' }]],
    alert: [['path', { d: 'M12 4 2.8 19.5h18.4z' }], ['path', { d: 'M12 10v4M12 17h.01' }]],
    shield: [['path', { d: 'M12 3l7 3v5c0 4.6-3 8.3-7 10-4-1.7-7-5.4-7-10V6z' }], ['path', { d: 'M9 12l2 2 4-4' }]],
    lock: [['rect', { x: 5, y: 10.5, width: 14, height: 10, rx: 2.2 }], ['path', { d: 'M8 10.5V8a4 4 0 0 1 8 0v2.5' }]],
    relay: [['path', { d: 'M3 12h4l3-7 4 14 3-7h4' }]],
    activity: [['circle', { cx: 12, cy: 12, r: 9 }], ['path', { d: 'M12 7v5l3 2' }]],
    key: [['circle', { cx: 8, cy: 15, r: 4 }], ['path', { d: 'M11 12l9-9M16.5 6.5l3 3M13.8 9.2l2 2' }]],
    trash: [['path', { d: 'M4 7h16M9.5 7V4.5h5V7M6.5 7l1 13h9l1-13' }]],
    pencil: [['path', { d: 'M4 20h4L19 9l-4-4L4 16z' }], ['path', { d: 'M13.5 6.5l4 4' }]],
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
  function brandMark() {
    const id = 'pn-g' + (++gradientCount);
    const svg = document.createElementNS(SVG_NS, 'svg');
    svg.setAttribute('viewBox', '0 0 32 32');
    svg.setAttribute('class', 'brand-mark');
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

  function brand() {
    return h('div', { class: 'brand' }, brandMark(),
      h('div', null, h('div', { class: 'brand-name' }, 'PALVENI NODE'), h('div', { class: 'brand-sub' }, t('node'))));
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

  const session = {
    token: sessionStorage.getItem('pn.token') || localStorage.getItem('pn.token'),
    mode: null,
    user: null,
  };
  let demo = false;

  class ApiError extends Error {
    constructor(status, code, message) { super(message); this.status = status; this.code = code; }
  }

  function keepToken(token, remember) {
    session.token = token;
    sessionStorage.removeItem('pn.token');
    localStorage.removeItem('pn.token');
    if (token) (remember ? localStorage : sessionStorage).setItem('pn.token', token);
  }

  async function api(method, path, body) {
    if (demo) return demoApi(method, path, body);
    const headers = { 'X-Palveni-Request': '1' };
    if (body !== undefined) headers['Content-Type'] = 'application/json';
    if (session.token && session.mode !== 'gateway') headers.Authorization = 'Bearer ' + session.token;
    const response = await fetch(BASE + path, {
      method, headers, body: body === undefined ? undefined : JSON.stringify(body),
      cache: 'no-store', credentials: 'same-origin', referrerPolicy: 'no-referrer', redirect: 'error',
    });
    if (response.status === 204) return null;
    const data = await response.json().catch(() => null);
    if (response.status === 401 && data && data.error === 'signed_out') {
      keepToken(null);
      renderSignIn(t('sessionEnded'));
      throw new ApiError(401, 'signed_out', t('sessionEnded'));
    }
    if (!response.ok) {
      throw new ApiError(response.status, data && data.error, (data && data.message) || response.statusText);
    }
    return data;
  }

  function failed(error) {
    if (error && error.code === 'signed_out') return;
    toast(t('failed', { message: error && error.message ? error.message : String(error) }), false);
  }

  // ------------------------------------------------------------------ demo

  // Made-up data for screenshots (#demo). It makes no requests at all.
  const DEMO = (() => {
    const at = (secondsAgo) => now() - secondsAgo;
    const relays = [
      ['https://relay-east.example.net:3341/', 18, true],
      ['https://relay-west.example.net:3341/', 146, false],
      ['https://relay-data.example.net:3351/', 21, false],
    ];
    return {
      status: {
        version: '0.2.7', nodeKey: '5f0c9d2a41b7e86c3d10a9f2e47b6c58d93a0e1f2b4c6d8e0a1b3c5d7e9f1a2b', name: 'home-nas',
        controlUrl: 'https://connect.example.com', dataDir: '/var/packages/PalveniNode/var',
        account: { ownerName: 'alice', controlUrl: 'https://connect.example.com', deviceId: 'dev_01', enrolledAt: at(9 * 86400), enrolledWith: 'code' },
        enrolling: null, enrollError: null, running: true, online: true, suspended: false, lastSyncAt: at(6),
        homeRelay: relays[0][0], relays: relays.map(([url, rttMs, home]) => ({ url, rttMs, home })), tunnels: 3,
        network: { relays: [], udpV4: true, udpV6: true, mappingVaries: false, measuredAt: at(20) },
        lock: { locked: true, keys: ['7aa9-5f00-ab30-7937'], generation: 2, firstLockUntil: null },
        services: 4, web: { enabled: true, openUntil: null, listening: ['0.0.0.0:7272', '[::]:7272'], passwordSet: true, gateway: false },
        update: { currentVersion: '0.2.7', latestVersion: null, updateAvailable: false, canSelfUpdate: true, installKind: 'standalone', manualCommand: null, assetUrl: null, pendingRestartVersion: null },
        now: now(),
      },
      services: () => [
        ['navidrome', 'Navidrome', 'subsonic', '127.0.0.1:4533', 'config'],
        ['subsonic', lang === 'zh' ? '家里的音乐' : 'Music at home', 'subsonic', '192.168.1.10:4533', 'managed'],
        ['smb', lang === 'zh' ? '照片和文档' : 'Photos and documents', 'smb', '192.168.1.10:445', 'managed'],
        ['jellyfin', 'Jellyfin', 'http', '127.0.0.1:8096', 'managed'],
      ].map(([id, name, kind, target, source]) => ({ id, name, kind, target, source })),
      found: [
        { name: 'Plex', kind: 'http', target: '127.0.0.1:32400' },
        { name: 'Audiobookshelf', kind: 'http', target: '127.0.0.1:13378' },
      ],
      logs: [
        'INFO palveni_connect_node::node: node listening node=5f0c9d2a… owner=alice relays=3',
        'INFO palveni_connect_node::node: tunnel open client=8be1… user=alice relay=false',
        'INFO palveni_connect_node::node: services changed services=4',
        'WARN palveni_connect_node::node: service unreachable service=jellyfin error=Connection refused',
        'INFO palveni_connect_node::node: tunnel open client=41d7… user=bob relay=false',
      ].map((line, index) => ({ seq: index + 1, line: '2026-12-05T08:1' + index + ':0' + index + 'Z  ' + line })),
    };
  })();

  function demoApi(method, path) {
    const query = new URLSearchParams(location.hash.split('?')[1] || '');
    if (path === 'v1/session') return { mode: 'tcp', setupRequired: query.has('setup'), signedIn: !query.has('signin') && !query.has('setup'), user: null };
    if (path === 'v1/status') {
      if (query.has('code')) {
        return Object.assign({}, DEMO.status, {
          account: null, running: false, online: false, tunnels: 0, relays: [], homeRelay: null, lastSyncAt: null,
          lock: { locked: false, keys: [], generation: 0, firstLockUntil: null },
          enrolling: { short: 'KX7M-4QPD', full: 'KX7M-4QPD-9WTH-C3NB', expiresAt: now() + 540 },
        });
      }
      return DEMO.status;
    }
    if (path === 'v1/services' && method === 'GET') return DEMO.services();
    if (path === 'v1/services/probe') return DEMO.found;
    if (path === 'v1/update/check') {
      DEMO.status.update = Object.assign({}, DEMO.status.update, { latestVersion: '0.2.8', updateAvailable: true });
      return DEMO.status.update;
    }
    if (path === 'v1/update/apply') {
      DEMO.status.version = '0.2.8';
      DEMO.status.update = Object.assign({}, DEMO.status.update, { currentVersion: '0.2.8', updateAvailable: false, pendingRestartVersion: '0.2.8' });
      return DEMO.status.update;
    }
    if (path.startsWith('v1/logs')) return DEMO.logs;
    return {};
  }

  // ------------------------------------------------------------------ routing

  function applyTheme() {
    const query = new URLSearchParams(location.hash.split('?')[1] || '');
    const chosen = (demo && query.get('theme')) || localStorage.getItem('pn.theme');
    if (chosen === 'dark' || chosen === 'light') document.documentElement.dataset.theme = chosen;
    else delete document.documentElement.dataset.theme;
  }

  function currentTheme() {
    const chosen = document.documentElement.dataset.theme;
    if (chosen) return chosen;
    return window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
  }

  function switchTheme() {
    localStorage.setItem('pn.theme', currentTheme() === 'dark' ? 'light' : 'dark');
    render().catch(failed);
  }

  function switchLanguage() {
    lang = lang === 'zh' ? 'en' : 'zh';
    localStorage.setItem('pn.lang', lang);
    render().catch(failed);
  }

  function route() {
    const hash = location.hash.replace(/^#/, '').split('?')[0];
    const isDemo = hash === 'demo' || hash.startsWith('demo/');
    const rest = (isDemo ? hash.slice(4) : hash).replace(/^\//, '');
    return { isDemo, page: PAGES.includes(rest) ? rest : 'overview' };
  }

  function href(page) { return (demo ? '#demo/' : '#/') + page; }

  let timer = null;
  function every(seconds, work) {
    if (timer) clearInterval(timer);
    timer = setInterval(() => {
      if (document.hidden) return;
      work().catch(() => null);
    }, seconds * 1000);
  }

  async function render() {
    if (timer) { clearInterval(timer); timer = null; }
    const { isDemo, page } = route();
    demo = isDemo;
    applyTheme();
    document.documentElement.lang = lang === 'zh' ? 'zh-CN' : 'en';
    let info;
    try {
      info = await api('GET', 'v1/session');
    } catch (error) {
      if (error.status === 403) return renderBlocked(error.code === 'not_admin' ? t('notAdmin') : error.message);
      return renderSignIn(error.message);
    }
    session.mode = info.mode;
    session.user = info.user;
    if (info.mode === 'tcp' && info.setupRequired) return renderSetup();
    if (!info.signedIn) return renderSignIn();
    renderShell(page);
  }

  // ------------------------------------------------------------------ sign-in

  function renderBlocked(message) {
    $app.replaceChildren(h('div', { class: 'login' }, h('div', { class: 'login-card' },
      brand(), h('p', { class: 'form-error', role: 'alert' }, message))));
  }

  function authCard(title, form, note) {
    return h('div', { class: 'login' }, h('div', { class: 'login-card' },
      brand(), h('h1', null, title), form,
      h('p', { class: 'login-note' }, note),
      h('div', { class: 'login-note' }, h('button', { class: 'btn ghost small', type: 'button', title: t('switchLang'), 'aria-label': t('switchLang'), onclick: switchLanguage }, icon('globe', 14), t('langCode')))));
  }

  function authError(error) {
    if (error.status === 429) return t('tooMany');
    if (error.status === 401) return t('wrong');
    return error.message;
  }

  function renderSignIn(message) {
    const error = h('div', { class: 'form-error', role: 'alert' }, message || '');
    const password = h('input', { id: 'password', type: 'password', autocomplete: 'current-password', required: true, autofocus: true });
    const remember = h('input', { id: 'remember', type: 'checkbox' });
    const submit = h('button', { class: 'btn primary block', type: 'submit' }, t('signIn'));
    const form = h('form', { novalidate: true },
      h('div', { class: 'field' }, h('label', { for: 'password' }, t('password')), password),
      h('label', { class: 'check', for: 'remember' }, remember, t('remember')),
      error, submit);
    form.addEventListener('submit', async (event) => {
      event.preventDefault();
      if (demo) { location.hash = '#demo/overview'; return; }
      submit.disabled = true;
      error.textContent = '';
      try {
        const signed = await api('POST', 'v1/session', { password: password.value, remember: remember.checked });
        password.value = '';
        keepToken(signed.token, remember.checked);
        await render();
        return;
      } catch (failure) {
        error.textContent = authError(failure);
      }
      submit.disabled = false;
    });
    $app.replaceChildren(authCard(t('signInTitle'), form, t('loginNote')));
  }

  function renderSetup() {
    const error = h('div', { class: 'form-error', role: 'alert' });
    const code = h('input', { id: 'code', autocomplete: 'one-time-code', required: true, autofocus: true, placeholder: 'XXXX-XXXX-XX', spellcheck: 'false' });
    const password = h('input', { id: 'password', type: 'password', autocomplete: 'new-password', required: true, minlength: 10 });
    const remember = h('input', { id: 'remember', type: 'checkbox' });
    const submit = h('button', { class: 'btn primary block', type: 'submit' }, t('setPassword'));
    const form = h('form', { novalidate: true },
      h('div', { class: 'field' }, h('label', { for: 'code' }, t('setupCode')), code),
      h('div', { class: 'field' }, h('label', { for: 'password' }, t('newPassword')), password),
      h('label', { class: 'check', for: 'remember' }, remember, t('remember')),
      error, submit);
    form.addEventListener('submit', async (event) => {
      event.preventDefault();
      if (demo) { location.hash = '#demo/overview'; return; }
      submit.disabled = true;
      error.textContent = '';
      try {
        const signed = await api('POST', 'v1/setup', { code: code.value, password: password.value, remember: remember.checked });
        password.value = '';
        keepToken(signed.token, remember.checked);
        await render();
        return;
      } catch (failure) {
        error.textContent = authError(failure);
      }
      submit.disabled = false;
    });
    $app.replaceChildren(authCard(t('setupTitle'), form, t('setupNote')));
  }

  // ------------------------------------------------------------------ shell

  function renderShell(page) {
    const nav = h('nav', { class: 'nav' }, PAGES.map((name) => h('a', {
      href: href(name), class: name === page ? 'active' : '', 'aria-current': name === page ? 'page' : null,
    }, icon(name), h('span', { class: 'label' }, t(name)))));
    const signOut = session.mode === 'tcp' ? h('button', { class: 'btn ghost small', type: 'button', title: t('signOut'), onclick: async () => {
      if (!demo) await api('DELETE', 'v1/session').catch(() => null);
      keepToken(null);
      renderSignIn();
    } }, icon('logout', 16), h('span', { class: 'label' }, t('signOut'))) : null;
    const who = session.user || t('administrator');
    const sidebar = h('aside', { class: 'sidebar' },
      brand(), nav,
      h('div', { class: 'sidebar-foot' },
        h('div', { class: 'me' }, h('div', { class: 'avatar' }, who.slice(0, 1).toUpperCase()),
          h('div', { class: 'who' }, h('b', null, who), h('span', null, session.mode === 'gateway' ? t('viaNas') : t('passwordSignIn')))),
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

  // A form in a dialog; `send` returns a message, or throws to keep it open.
  function formDialog(title, note, fields, send) {
    return modal((box, close) => {
      const error = h('div', { class: 'form-error', role: 'alert' });
      const inputs = fields.map((field) => field.options
        ? h('select', { id: 'f-' + field.name, class: 'select' }, field.options.map(([value, label]) => h('option', { value, selected: value === field.value }, label)))
        : h('input', { id: 'f-' + field.name, value: field.value || '', placeholder: field.placeholder || null, autocomplete: 'off', spellcheck: 'false', type: field.secret ? 'password' : 'text' }));
      const submit = h('button', { class: 'btn primary', type: 'submit' }, t('save'));
      const form = h('form', { novalidate: true },
        fields.map((field, index) => h('div', { class: 'field' }, h('label', { for: 'f-' + field.name }, field.label), inputs[index])),
        error,
        h('div', { class: 'buttons' }, h('button', { class: 'btn', type: 'button', onclick: () => close(false) }, t('cancel')), submit));
      form.addEventListener('submit', async (event) => {
        event.preventDefault();
        submit.disabled = true;
        error.textContent = '';
        const values = Object.fromEntries(fields.map((field, index) => [field.name, inputs[index].value.trim()]));
        try {
          const message = await send(values);
          close(true);
          if (message) toast(message, true);
        } catch (failure) {
          error.textContent = failure.message;
          submit.disabled = false;
        }
      });
      append(box, [h('h3', null, icon('services', 20), title), note ? h('p', null, note) : null, form]);
    });
  }

  // ------------------------------------------------------------------ overview

  function stateOf(status) {
    if (!status.account) return [t('waiting'), 'warn'];
    if (status.suspended) return [t('refused'), 'bad'];
    if (status.online) return [t('online'), 'good'];
    return [t('connecting'), 'warn'];
  }

  function shortUrl(url) {
    return url.replace(/^https?:\/\//, '').replace(/\/$/, '');
  }

  async function overviewPage(main) {
    topbar(main, 'overview');
    const area = h('div');
    main.append(area);
    const draw = async () => {
      const status = await api('GET', 'v1/status');
      const [word, tone] = stateOf(status);
      const lockSub = status.lock.firstLockUntil
        ? t('lockWindow', { d: duration(status.lock.firstLockUntil - status.now) })
        : (status.lock.keys[0] || '');
      const stats = h('div', { class: 'grid stats' },
        stat({ label: t('state'), glyph: 'activity', value: word, valueClass: tone === 'good' ? 'on' : 'off', sub: status.lastSyncAt ? t('syncedAgo', { ago: ago(status.lastSyncAt) }) : '', ratio: status.online ? 1 : 0.15, tone: tone === 'good' ? 'good' : '' }),
        stat({ label: t('accountCard'), glyph: 'account', value: status.account ? status.account.ownerName : t('notJoined'), sub: status.account ? shortUrl(status.account.controlUrl) : shortUrl(status.controlUrl), ratio: status.account ? 1 : 0, tone: 'good' }),
        stat({ label: t('tunnels'), glyph: 'relay', value: status.tunnels, sub: t('tunnelsSub'), ratio: Math.min(1, status.tunnels / 8), tone: 'info' }),
        stat({ label: t('servicesCard'), glyph: 'services', value: status.services, sub: t('servicesCardSub'), ratio: Math.min(1, status.services / 8), tone: 'info' }),
        stat({ label: t('lock'), glyph: 'lock', value: status.lock.locked ? t('locked', { n: status.lock.keys.length }) : t('unlocked'), valueClass: status.lock.locked ? 'on' : 'off', sub: lockSub, ratio: status.lock.locked ? 1 : 0, tone: 'good' }));
      const relayRows = status.relays.map((relay) => h('tr', null,
        h('td', { class: 'mono' }, shortUrl(relay.url)),
        h('td', { class: 'num' }, relay.rttMs === null || relay.rttMs === undefined ? '—' : relay.rttMs + ' ms'),
        h('td', null, relay.home ? pill(t('home'), 'accent') : null)));
      const net = status.network || {};
      const direct = net.mappingVaries === false ? pill(t('directEasy'), 'good')
        : net.mappingVaries === true ? pill(t('directHard'), 'warn') : pill(t('notMeasured'), '');
      const kv = (pairs) => h('dl', { class: 'kv' }, pairs.map(([label, value]) => [h('dt', null, label), h('dd', null, value)]));
      const upd = status.update || {};
      const verActions = [h('span', { class: 'mono' }, 'v' + status.version)];
      if (upd.pendingRestartVersion) {
        verActions.push(' ', pill('↻ v' + upd.pendingRestartVersion, 'good'));
      } else if (upd.updateAvailable && upd.latestVersion) {
        if (upd.canSelfUpdate) {
          verActions.push(' ', h('button', {
            class: 'btn small primary', type: 'button',
            onclick: async () => {
              if (!await confirmDialog(t('updateConfirmTitle', { v: upd.latestVersion }), t('updateConfirmBody'), false)) return;
              toast(t('updatingToast', { v: upd.latestVersion }), true);
              try {
                const res = await api('POST', 'v1/update/apply', { restart: true });
                toast(t('updatedToast', { v: res.pendingRestartVersion || upd.latestVersion }), true);
                setTimeout(() => draw().catch(() => null), 1800);
              } catch (err) { failed(err); }
            },
          }, t('updateNow', { v: upd.latestVersion })));
        } else if (typeof upd.assetUrl === 'string' && upd.assetUrl.startsWith('https://')) {
          verActions.push(' ', h('a', {
            class: 'btn small primary', href: upd.assetUrl, target: '_blank', rel: 'noopener noreferrer',
          }, t('downloadPkg', { v: upd.latestVersion })));
        } else if (upd.manualCommand) {
          verActions.push(' ', pill('v' + upd.latestVersion, 'accent'), ' ', h('code', { class: 'mono' }, upd.manualCommand));
        } else {
          verActions.push(' ', pill('→ v' + upd.latestVersion, 'accent'));
        }
      } else {
        verActions.push(' ', h('button', {
          class: 'btn small ghost', type: 'button',
          onclick: async (ev) => {
            ev.currentTarget.disabled = true;
            try {
              const res = await api('POST', 'v1/update/check', {});
              if (!res.updateAvailable) toast(t('upToDate', { v: res.currentVersion || status.version }), true);
              await draw();
            } catch (err) { failed(err); }
          },
        }, t('checkUpdate')));
      }
      const network = card(t('network'), 'globe', kv([
        [t('udp4'), pill(net.udpV4 ? t('yes') : t('no'), net.udpV4 ? 'good' : '')],
        [t('udp6'), pill(net.udpV6 ? t('yes') : t('no'), net.udpV6 ? 'good' : '')],
        [t('direct'), direct],
        [t('control'), h('span', { class: 'mono' }, shortUrl(status.controlUrl))],
        [t('dataDir'), h('span', { class: 'mono' }, status.dataDir)],
        [t('version'), h('div', { class: 'row-actions' }, verActions)],
      ]));
      const posture = [['lock', t('secE2e')], ['services', t('secOnly')], ['globe', t('secPage')], ['shield', t('secLock')]]
        .map(([glyph, text]) => h('div', { class: 'list-row' }, icon(glyph, 17), h('div', { class: 'grow' }, text)));
      area.replaceChildren(stats,
        h('div', { class: 'grid split' },
          tableCard(t('relays'), 'relay', [t('relayCol'), t('rttCol'), ''], relayRows, t('noRelays')),
          network),
        h('div', { class: 'grid split' }, card(t('secTitle'), 'shield', h('div', { class: 'list' }, posture))));
    };
    await draw();
    every(3, draw);
  }

  // ------------------------------------------------------------------ services

  const KINDS = ['http', 'https', 'subsonic', 'smb', 'webdav', 'tcp'];

  function kindOptions(current) {
    const options = [['', t('kindAuto')]].concat(KINDS.map((kind) => [kind, kind]));
    if (current && !KINDS.includes(current)) options.push([current, current]);
    return options;
  }

  function addDialog(prefill) {
    return formDialog(t('addTitle'), t('addNote'), [
      { name: 'name', label: t('name'), value: prefill && prefill.name },
      { name: 'target', label: t('target'), value: prefill && prefill.target, placeholder: t('targetHint') },
      { name: 'kind', label: t('kind'), value: (prefill && prefill.kind) || '', options: kindOptions(prefill && prefill.kind) },
    ], async (values) => {
      await api('POST', 'v1/services', { name: values.name, target: values.target, kind: values.kind || null });
      return t('added');
    });
  }

  async function servicesPage(main) {
    topbar(main, 'services');
    const area = h('div');
    main.append(area);
    const draw = async () => {
      const services = await api('GET', 'v1/services');
      const rows = services.map((service) => {
        const editable = service.source === 'managed';
        const source = service.source === 'config' ? pill(t('fromConfig'), 'plain')
          : service.shadowed ? pill(t('shadowed'), 'warn') : pill(t('fromAdded'), 'info');
        const action = (label, glyph, work, danger) => h('button', {
          class: 'btn small' + (danger ? ' danger' : ''), type: 'button', title: editable ? label : t('inConfig'), disabled: !editable,
          onclick: () => work().then((changed) => { if (changed) draw().catch(failed); }).catch(failed),
        }, icon(glyph, 14), label);
        return h('tr', null,
          h('td', { class: 'name' }, service.name),
          h('td', { class: 'mono' }, service.id),
          h('td', null, h('span', { class: 'tag' }, service.kind)),
          h('td', { class: 'mono' }, service.target),
          h('td', null, source),
          h('td', { class: 'actions' }, h('div', { class: 'row-actions' },
            action(t('rename'), 'pencil', () => formDialog(t('renameTitle', { name: service.name }), t('renameNote'),
              [{ name: 'name', label: t('name'), value: service.name }],
              async (values) => { await api('PATCH', 'v1/services/' + encodeURIComponent(service.id), { name: values.name }); return t('saved'); })),
            action(t('edit'), 'relay', () => formDialog(t('editTitle', { name: service.name }), t('editNote'), [
              { name: 'target', label: t('target'), value: service.target },
              { name: 'kind', label: t('kind'), value: service.kind, options: kindOptions(service.kind) },
            ], async (values) => {
              await api('PATCH', 'v1/services/' + encodeURIComponent(service.id), { target: values.target, kind: values.kind || service.kind });
              return t('saved');
            })),
            action(t('remove'), 'trash', async () => {
              if (!await confirmDialog(t('removeTitle', { name: service.name }), t('removeBody'), true)) return false;
              await api('DELETE', 'v1/services/' + encodeURIComponent(service.id));
              toast(t('removed'), true);
              return true;
            }, true))));
      });
      const actions = h('div', { class: 'row-actions' },
        h('button', { class: 'btn small', type: 'button', onclick: () => find().then((changed) => { if (changed) draw().catch(failed); }).catch(failed) }, icon('search', 14), t('find')),
        h('button', { class: 'btn small primary', type: 'button', onclick: () => addDialog().then((changed) => { if (changed) draw().catch(failed); }).catch(failed) }, icon('plus', 14), t('add')));
      area.replaceChildren(tableCard(t('services'), 'services',
        [t('name'), 'id', t('kind'), t('target'), t('from'), ''], rows, t('noServices'), actions));
    };
    await draw();
  }

  async function find() {
    toast(t('looking'), true);
    const found = await api('POST', 'v1/services/probe');
    if (!found.length) { toast(t('foundNone'), true); return false; }
    const chosen = await modal((box, close) => append(box, [
      h('h3', null, icon('search', 20), t('foundTitle')),
      h('p', null, t('foundNote')),
      h('div', { class: 'found' }, found.map((service) => h('div', { class: 'list-row' },
        h('div', { class: 'grow' }, h('div', { class: 'title' }, service.name), h('div', { class: 'meta mono' }, service.target + ' · ' + service.kind)),
        h('button', { class: 'btn small primary', type: 'button', onclick: () => close(service) }, icon('plus', 14), t('add'))))),
      h('div', { class: 'buttons' }, h('button', { class: 'btn', type: 'button', onclick: () => close(false) }, t('cancel'))),
    ]));
    if (!chosen) return false;
    return addDialog(chosen);
  }

  // ------------------------------------------------------------------ account

  async function accountPage(main) {
    topbar(main, 'account');
    const area = h('div');
    main.append(area);
    const stack = h('div', { class: 'stack' });
    let joinCard = null;
    const draw = async () => {
      const status = await api('GET', 'v1/status');
      if (status.account) {
        const account = status.account;
        const how = account.enrolledWith === 'code' ? t('withCode') : account.enrolledWith === 'key' ? t('withKey') : '';
        area.replaceChildren(card(t('account'), 'account',
          h('p', null, h('b', null, t('ownedBy', { name: account.ownerName }))),
          h('dl', { class: 'kv' },
            h('dt', null, t('control')), h('dd', { class: 'mono' }, account.controlUrl),
            h('dt', null, t('nodeKey')), h('dd', { class: 'mono' }, status.nodeKey),
            account.enrolledAt ? [h('dt', null, ''), h('dd', null, t('joinedWith', { when: when(account.enrolledAt) + ' ', how }))] : null),
          h('div', { class: 'callout' }, icon('info', 18), h('div', null, t('notYours')))));
        return;
      }
      const children = [];
      if (status.enrolling) {
        const code = status.enrolling;
        children.push(h('div', { class: 'code-box' },
          code.short ? [h('div', { class: 'code-label' }, t('onNetwork')), h('div', { class: 'code-big short' }, code.short)] : null,
          h('div', { class: 'code-label' }, t('anywhere')), h('div', { class: 'code-big' }, code.full),
          h('p', { class: 'code-note' }, t('codeValid', { d: duration(code.expiresAt - status.now) }))),
        h('button', { class: 'btn small', type: 'button', onclick: () => api('DELETE', 'v1/enroll').then(draw).catch(failed) }, t('stopCode')));
      } else {
        children.push(h('p', null, h('b', null, t('notJoinedYet'))), h('p', null, t('joinHow')),
          h('button', { class: 'btn primary', type: 'button', onclick: async () => {
            toast(t('waitingCode'), true);
            await api('POST', 'v1/enroll', {}).catch(failed);
            setTimeout(() => draw().catch(failed), 800);
          } }, icon('key', 15), t('showCode')));
      }
      if (status.enrollError) children.push(h('p', { class: 'form-error' }, status.enrollError));
      // The key form is built once, so a refresh never wipes what is typed.
      if (!joinCard) {
        const key = h('input', { id: 'key', type: 'password', autocomplete: 'off', spellcheck: 'false', placeholder: 'pck_…' });
        const join = h('form', { class: 'inline-form', novalidate: true },
          h('div', { class: 'field' }, h('label', { for: 'key' }, t('key')), key),
          h('button', { class: 'btn', type: 'submit' }, t('join')));
        join.addEventListener('submit', async (event) => {
          event.preventDefault();
          try {
            const reply = await api('POST', 'v1/enroll', { key: key.value.trim() });
            key.value = '';
            toast(t('joined', { name: reply.account ? reply.account.ownerName : '' }), true);
            await draw();
          } catch (error) { failed(error); }
        });
        joinCard = card(t('enterKey'), 'key', join);
      }
      const top = card(t('account'), 'account', children);
      if (!stack.isConnected) area.replaceChildren(stack);
      stack.replaceChildren(top, joinCard);
    };
    await draw();
    every(3, draw);
  }

  // ------------------------------------------------------------------ log

  async function logPage(main) {
    const filter = h('input', { id: 'warn', type: 'checkbox' });
    topbar(main, 'log', h('label', { class: 'check', for: 'warn' }, filter, t('warningsOnly')));
    const pre = h('pre', { class: 'log' });
    main.append(h('section', { class: 'card' }, pre));
    let lines = [];
    const show = () => {
      const shown = lines.filter((line) => !filter.checked || /WARN|ERROR/.test(line.line));
      const atBottom = pre.scrollTop + pre.clientHeight >= pre.scrollHeight - 8;
      pre.replaceChildren(...(shown.length ? shown.map((line) => h('div', { class: /ERROR/.test(line.line) ? 'error' : /WARN/.test(line.line) ? 'warn' : '' }, line.line)) : [t('nothingLogged')]));
      if (atBottom) pre.scrollTop = pre.scrollHeight;
    };
    filter.addEventListener('change', show);
    const pull = async () => {
      const after = lines.length ? lines[lines.length - 1].seq : 0;
      const fresh = await api('GET', 'v1/logs?after=' + after);
      if (fresh.length && fresh[0].seq <= after) lines = [];
      lines = lines.concat(fresh).slice(-2000);
      show();
    };
    await pull();
    pre.scrollTop = pre.scrollHeight;
    every(2, pull);
  }

  // ------------------------------------------------------------------ settings

  async function settingsPage(main) {
    topbar(main, 'settings');
    const status = await api('GET', 'v1/status');
    const web = status.web || {};
    const lines = [];
    if (web.gateway && session.mode === 'gateway') lines.push(t('pageGateway'));
    if (web.listening && web.listening.length) lines.push(t('pageListening', { where: web.listening.join(', ') }));
    if (web.enabled) lines.push(t('pageAlways'));
    else if (web.openUntil) lines.push(t('pageUntil', { when: when(web.openUntil) }));
    const cards = [card(t('pageTitle'), 'globe', h('div', { class: 'list' }, lines.map((line) => h('div', { class: 'list-row' }, h('div', { class: 'grow' }, line)))))];
    if (session.mode === 'tcp') {
      const current = h('input', { id: 'current', type: 'password', autocomplete: 'current-password' });
      const next = h('input', { id: 'next', type: 'password', autocomplete: 'new-password', minlength: 10 });
      const error = h('div', { class: 'form-error', role: 'alert' });
      const form = h('form', { novalidate: true },
        h('div', { class: 'field' }, h('label', { for: 'current' }, t('currentPassword')), current),
        h('div', { class: 'field' }, h('label', { for: 'next' }, t('newPassword')), next),
        error, h('button', { class: 'btn primary', type: 'submit' }, t('changePassword')));
      form.addEventListener('submit', async (event) => {
        event.preventDefault();
        error.textContent = '';
        try {
          const signed = await api('POST', 'v1/password', { current: current.value, password: next.value });
          current.value = '';
          next.value = '';
          keepToken(signed.token, Boolean(localStorage.getItem('pn.token')));
          toast(t('passwordChanged'), true);
        } catch (failure) { error.textContent = authError(failure); }
      });
      cards.push(card(t('changePassword'), 'key', form));
    }
    cards.push(card(t('localOnly'), 'shield', h('div', { class: 'callout' }, icon('lock', 18), h('div', null, t('localOnlyBody')))));
    main.append(h('div', { class: 'grid split' }, cards));
  }

  const PAGE_VIEWS = {
    overview: overviewPage,
    services: servicesPage,
    account: accountPage,
    log: logPage,
    settings: settingsPage,
  };

  window.addEventListener('hashchange', () => render().catch(failed));
  render().catch(failed);
})();
