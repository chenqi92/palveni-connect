//! `palveni-node autostart` on macOS: a launchd daemon that starts the node
//! at boot, before anyone signs in, as the user who set it up.
//!
//! A daemon, not a launch agent: macOS lets launchd daemons reach the local
//! network without asking (Apple TN3179), while a launch agent would need
//! the Local Network permission, which a program outside an app bundle
//! cannot usefully ask for. `UserName` keeps it from running as root.

use std::path::{Path, PathBuf};

pub const LABEL: &str = "com.palveni.node";
/// The control server the apps use by default, and its signing key.
pub const DEFAULT_CONTROL_URL: &str = "https://connect.palveni.com";
pub const DEFAULT_SERVER_KEY: &str =
    "80056095987ae92843531e29264996cd3f56d1da405c3369e61942b98930e87e";
pub const PLIST: &str = "/Library/LaunchDaemons/com.palveni.node.plist";

/// Where a user's node keeps its configuration and data on macOS.
pub fn support_dir(home: &Path) -> PathBuf {
    home.join("Library/Application Support/Palveni Node")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The launchd property list for the node.
pub fn plist(binary: &Path, config: &Path, log: &Path, user: &str) -> String {
    let arguments = [
        binary.display().to_string(),
        "--config".to_owned(),
        config.display().to_string(),
        "run".to_owned(),
        "--log-file".to_owned(),
        log.display().to_string(),
    ]
    .iter()
    .map(|argument| format!("        <string>{}</string>\n", escape(argument)))
    .collect::<String>();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{LABEL}</string>
    <key>ProgramArguments</key>
    <array>
{arguments}    </array>
    <key>UserName</key>
    <string>{user}</string>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>ThrottleInterval</key>
    <integer>10</integer>
    <key>ProcessType</key>
    <string>Background</string>
    <key>StandardOutPath</key>
    <string>/dev/null</string>
    <key>StandardErrorPath</key>
    <string>{stderr}</string>
</dict>
</plist>
"#,
        user = escape(user),
        stderr = escape(&log.with_extension("err").display().to_string()),
    )
}

/// A node.toml for a Mac set up by `autostart enable`: the web page on,
/// on this Mac only.
pub fn default_config(control_url: &str, server_key: Option<&str>, data_dir: &Path) -> String {
    let key = server_key.map_or_else(
        || {
            "# server_key = \"<64 hex characters: palveni-connect key on the control server>\"\n"
                .to_owned()
        },
        |key| format!("server_key = \"{key}\"\n"),
    );
    format!(
        "# Palveni Connect home node on this Mac. Services: paln, or\n\
         # palveni-node service add <name> --target host:port\n\
         control_url = \"{control_url}\"\n\
         {key}\
         data_dir = \"{}\"\n\
         \n\
         # The web page, on this Mac only: http://127.0.0.1:7272\n\
         [web]\n\
         enabled = true\n\
         listen = [\"127.0.0.1:7272\"]\n",
        data_dir
            .display()
            .to_string()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_daemon_runs_as_the_user_with_the_configuration() {
        let home = Path::new("/Users/alice & bob");
        let dir = support_dir(home);
        let text = plist(
            Path::new("/usr/local/bin/palveni-node"),
            &dir.join("node.toml"),
            &dir.join("palveni-node.log"),
            "alice",
        );
        assert!(text.contains("<string>com.palveni.node</string>"));
        assert!(text.contains("<key>UserName</key>\n    <string>alice</string>"));
        assert!(text.contains(
            "<string>/Users/alice &amp; bob/Library/Application Support/Palveni Node/node.toml</string>"
        ));
        assert!(text.contains("<string>run</string>"));
        assert!(text.contains("palveni-node.err"));
        let config: crate::config::NodeConfig = toml::from_str(&default_config(
            "https://connect.example.com",
            Some("80056095987ae92843531e29264996cd3f56d1da405c3369e61942b98930e87e"),
            &dir.join("data"),
        ))
        .unwrap();
        config.validate().unwrap();
        assert!(config.web.enabled);
        assert_eq!(config.web.listen, ["127.0.0.1:7272"]);
        assert!(config.server_key.is_some());
    }
}
