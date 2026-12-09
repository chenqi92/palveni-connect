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
        Update: `sudo palveni-node update` (or press `u` in `sudo paln`); for
        automatic nightly updates install `palveni-node-update.service` and
        enable `palveni-node-update.timer`.
macOS:  Palveni Node.app (.dmg) runs as a menu-bar and desktop app without
        requiring a terminal; clear quarantine on first open if not notarized:
            xattr -cr "/Applications/Palveni Node.app"
        For the standalone CLI binary, clear quarantine with:
            xattr -d com.apple.quarantine palveni-node
        Start CLI daemon at boot:  sudo ./palveni-node autostart enable
        It writes ~/Library/Application Support/Palveni Node/node.toml if
        there is none, with the web page on this Mac only.
Windows: Run PalveniNode.exe for the graphical window & system-tray app
        (supports Start at Login and sleep prevention). palveni-node.exe and
        paln.exe provide the CLI and terminal console.

Full documentation: https://github.com/chenqi92/palveni-connect#home-node

家庭节点
--------
palveni-node 是节点程序；以 paln 的名字运行时打开终端界面。
macOS 桌面版打开 .dmg 拖入 Applications 后运行 Palveni Node.app（未公证时先执行
xattr -cr "/Applications/Palveni Node.app"）；Windows 桌面版运行安装包或双击
PalveniNode.exe 即可在系统托盘与图形界面中管理节点、服务与开机自启。
命令行用法：
1. 按示例写 node.toml；2. palveni-node --config node.toml run；
3. paln 里「账号」页按 c 显示加入代码，在 App 里输入；
4. palveni-node service add 家里的音乐 --target 127.0.0.1:4533 添加服务，立即生效。
网页管理默认关：node.toml 里 [web] enabled = true，或 palveni-node web open 1h 临时开放，
只在本机和局域网能打开，首次用打印出的设置码设密码。
macOS 命令行版暂未公证：先运行 xattr -d com.apple.quarantine palveni-node，
开机启动用 sudo ./palveni-node autostart enable。
