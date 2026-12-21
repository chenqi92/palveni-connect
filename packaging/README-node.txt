Palveni Connect home node
=========================

palveni-node   the node (command line, web page, and `paln` when started under that name)
paln           the terminal console: status, joining an account, services, log
node.toml      an example configuration

Quick start
-----------
1. Edit node.toml. Set control_url (default service https://connect.palveni.com),
   data_dir and name. Remove or replace the sample services before starting.
2. Run palveni-node --config node.toml run
3. In another terminal run paln --config node.toml and press c on Account.
   In the owner's app open Palveni Connect from the source list and choose
   Add Node. Within 10 minutes enter the first 8 characters on the same
   network or all 16 anywhere. Add node on the site always needs all 16.
4. Add missing services in paln or with a command like
   palveni-node --config node.toml service add "Music at home" --target 127.0.0.1:4533
   Select the service in the app and sign in to the service as usual.

Use the same node in another app
--------------------------------
Keep the original enrollment. For the default service open
https://palveni.com/account?tab=connect and look under My family.
If needed, choose Node Sharing > Link Website Account in the owner's app,
enter the pairing code under Link app on the site, then confirm in that app.
Choose Share on the node, select services, recipient type and duration.
In the other account's app use Node Sharing > Request Access with the invitation.
Check the device fingerprint, services and expiry before approving on the site.
For a locked node, approve locally with the existing private lock key instead.
  palveni-node --config node.toml sharing list
  palveni-node --config node.toml sharing approve <invitation-ID> --key <file>
Invite each receiving device separately. Keep keys and codes out of AI chats.
Full instructions and AI prompts
https://github.com/chenqi92/palveni-connect#one-node-for-several-apps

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
1. 编辑 node.toml，设置 control_url（默认服务为 https://connect.palveni.com）、
   data_dir 和 name，删除或替换示例服务。运行 palveni-node --config node.toml run。
2. 另开终端运行 paln --config node.toml，「账号」页按 c 显示加入码。
   在主人 App 的源列表打开 Palveni Connect，点「添加节点」，10 分钟内输入代码。
   同网可输入前 8 位，其他网络用完整 16 位。网站添加始终需要完整 16 位。
3. 在 paln 中添加缺少的服务，或执行
   palveni-node --config node.toml service add 家里的音乐 --target 127.0.0.1:4533
   在 App 里选择服务并登录。

给其他 App 或家人使用时保留原节点。默认服务在 https://palveni.com/account?tab=connect
的「我的家庭」管理。若还没列出主人账号，在主人 App「节点共享 › 关联网站账号」生成关联码，
网站点「关联 App」输入后，回到原 App 确认配对。在节点点「共享」，选择服务、对象和期限。
接收方用另一账号在「节点共享 › 申请访问」输入邀请码。逐台邀请，核对设备指纹、服务和期限。
未锁节点在网站批准，已锁节点在本机用上面的 sharing 命令和已有锁私钥审批。
代码和私钥不要发给 AI。操作指南和可复制提示词见
https://github.com/chenqi92/palveni-connect/blob/main/README.zh-CN.md

网页管理默认关：node.toml 里 [web] enabled = true，或 palveni-node web open 1h 临时开放，
只在本机和局域网能打开，首次用打印出的设置码设密码。
macOS 命令行版暂未公证：先运行 xattr -d com.apple.quarantine palveni-node，
开机启动用 sudo ./palveni-node autostart enable。
