Palveni Connect home node
=========================

palveni-node   the node (command line, web page, and `paln` when started under that name)
paln           the terminal console: status, joining an account, services, log
node.toml      an example configuration

Quick start
-----------
1. Write node.toml (see the example): control_url, data_dir, a name.
2. Run it:            palveni-node --config node.toml run
3. Open the console:  paln --config node.toml     (or: palveni-node --config node.toml console)
   Account › c shows the code to enter in the app (Settings › Palveni Connect › Add node).
4. Add services:      palveni-node --config node.toml service add "Music at home" --target 127.0.0.1:4533
   They apply at once; apps see the names within seconds.

The web page is off unless node.toml has [web] enabled = true, or you open it
for a while:  palveni-node web open 1h   (this machine and the home network
only; set the password with the setup code it prints).

Linux:  palveni-node.service is a hardened systemd unit; its header lists the
        steps. Use `sudo paln` to reach a node that runs as its own user.
macOS:  the binary is not signed yet. Before the first start, clear the
        download quarantine:
            xattr -d com.apple.quarantine palveni-node
        (or System Settings › Privacy & Security › Open Anyway after a first try).
        Start at boot:  sudo ./palveni-node autostart enable
        It writes ~/Library/Application Support/Palveni Node/node.toml if
        there is none, with the web page on this Mac only.

Full documentation: https://github.com/chenqi92/palveni-connect#home-node

家庭节点
--------
palveni-node 是节点程序；以 paln 的名字运行时打开终端界面。
1. 按示例写 node.toml；2. palveni-node --config node.toml run；
3. paln 里「账号」页按 c 显示加入代码，在 App 里输入；
4. palveni-node service add 家里的音乐 --target 127.0.0.1:4533 添加服务，立即生效。
网页管理默认关：node.toml 里 [web] enabled = true，或 palveni-node web open 1h 临时开放，
只在本机和局域网能打开，首次用打印出的设置码设密码。
macOS 版暂未签名：先运行 xattr -d com.apple.quarantine palveni-node，
开机启动用 sudo ./palveni-node autostart enable。
