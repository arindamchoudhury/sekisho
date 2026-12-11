//! How the tools sign in to an environment's MCP endpoint (D280): `tool`,
//! through each tool's own browser sign-in, or `cli`, through the bridge
//! (`sekisho mcp`). `sekisho use --mcp-sign-in auto|tool|cli` chooses;
//! the signed lock keeps the choice for each environment, so a folder used
//! both over SSH and at the desk doesn't switch back and forth.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::config::Vars;

/// How the tools sign in to the endpoint.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum McpSignIn {
    /// Each tool's own sign-in, in a browser.
    #[default]
    Tool,
    /// The bridge, `sekisho mcp`, which signs in as the CLI does.
    Cli,
}

impl McpSignIn {
    pub fn as_str(self) -> &'static str {
        match self {
            McpSignIn::Tool => "tool",
            McpSignIn::Cli => "cli",
        }
    }
}

/// Why it was chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// `--mcp-sign-in tool` or `cli`.
    Flag,
    /// `auto` over SSH.
    Ssh,
    /// `auto` without SSH or a key.
    Terminal,
    /// `SEKISHO_KEY` is set: never kept (D276).
    Key,
}

/// What an install chose, as the lock keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpChoice {
    pub sign_in: McpSignIn,
    pub why: Why,
}

impl McpChoice {
    /// Whether later installs keep it.
    pub fn is_kept(self) -> bool {
        self.why != Why::Key
    }
}

impl fmt::Display for McpChoice {
    /// How a sentence about it ends: "… sign in to the MCP endpoint {self}".
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let how = match self.sign_in {
            McpSignIn::Tool => "with their own browser sign-in",
            McpSignIn::Cli => "through `sekisho mcp`",
        };
        let why = match self.why {
            Why::Flag => "as --mcp-sign-in chose",
            Why::Ssh => "since this is an SSH session",
            Why::Terminal => "since this isn't an SSH session",
            Why::Key => "since SEKISHO_KEY is set",
        };
        write!(f, "{how}, {why}")
    }
}

/// `--mcp-sign-in`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpSignInFlag {
    Auto,
    Tool,
    Cli,
}

impl McpSignInFlag {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "auto" => Some(Self::Auto),
            "tool" => Some(Self::Tool),
            "cli" => Some(Self::Cli),
            _ => None,
        }
    }
}

/// The variables the bridge reads, which a tool that filters its servers'
/// environment must pass it by name, never by value: the server, the key,
/// `sekisho run`'s credential, the config folder and the log level; on
/// Linux also what Secret Service needs to reach the signed-in tokens.
pub fn bridge_vars() -> Vec<&'static str> {
    let mut vars = vec![
        "SEKISHO_URL",
        "SEKISHO_KEY",
        "SEKISHO_RUN_URL",
        "SEKISHO_RUN_KEY",
        "SEKISHO_CONFIG_DIR",
        "SEKISHO_MCP_LOG",
    ];
    if cfg!(target_os = "linux") {
        vars.extend(["DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR"]);
    }
    if cfg!(feature = "e2e") {
        vars.push("SEKISHO_E2E_PLAIN_HTTP");
    }
    vars
}

/// Whether this is an SSH session.
pub fn over_ssh(vars: &Vars) -> bool {
    vars.get("SSH_CONNECTION").is_some() || vars.get("SSH_TTY").is_some()
}

/// What an install uses: with `SEKISHO_KEY`, always the bridge; else the
/// flag; else the choice the lock kept; else `auto`'s.
pub fn choose(flag: Option<McpSignInFlag>, kept: Option<McpChoice>, vars: &Vars) -> McpChoice {
    let auto = || {
        if over_ssh(vars) {
            McpChoice {
                sign_in: McpSignIn::Cli,
                why: Why::Ssh,
            }
        } else {
            McpChoice {
                sign_in: McpSignIn::Tool,
                why: Why::Terminal,
            }
        }
    };
    if vars.get("SEKISHO_KEY").is_some() {
        return McpChoice {
            sign_in: McpSignIn::Cli,
            why: Why::Key,
        };
    }
    match flag {
        Some(McpSignInFlag::Tool) => McpChoice {
            sign_in: McpSignIn::Tool,
            why: Why::Flag,
        },
        Some(McpSignInFlag::Cli) => McpChoice {
            sign_in: McpSignIn::Cli,
            why: Why::Flag,
        },
        Some(McpSignInFlag::Auto) => auto(),
        None => kept.filter(|k| k.is_kept()).unwrap_or_else(auto),
    }
}

/// What the lock keeps after an install that chose `now`: a key's choice
/// never replaces one kept before.
pub fn to_keep(now: McpChoice, before: Option<McpChoice>) -> McpChoice {
    match before {
        Some(b) if !now.is_kept() && b.is_kept() => b,
        _ => now,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOOL: McpChoice = McpChoice {
        sign_in: McpSignIn::Tool,
        why: Why::Terminal,
    };
    const CLI_SSH: McpChoice = McpChoice {
        sign_in: McpSignIn::Cli,
        why: Why::Ssh,
    };

    fn vars(pairs: &[(&str, &str)]) -> Vars {
        Vars::from_pairs(pairs)
    }

    #[test]
    fn auto_uses_the_bridge_over_ssh_and_with_a_key() {
        assert_eq!(choose(None, None, &vars(&[])), TOOL);
        assert_eq!(
            choose(
                None,
                None,
                &vars(&[("SSH_CONNECTION", "10.0.0.2 5000 10.0.0.1 22")])
            ),
            CLI_SSH
        );
        assert_eq!(
            choose(None, None, &vars(&[("SSH_TTY", "/dev/pts/1")])),
            CLI_SSH
        );
        // Set but empty is unset.
        assert_eq!(choose(None, None, &vars(&[("SSH_TTY", "")])), TOOL);
        let key = choose(None, None, &vars(&[("SEKISHO_KEY", "sek_a_b")]));
        assert_eq!(
            key,
            McpChoice {
                sign_in: McpSignIn::Cli,
                why: Why::Key
            }
        );
        assert!(!key.is_kept());
        assert_eq!(
            choose(
                Some(McpSignInFlag::Auto),
                Some(TOOL),
                &vars(&[("SSH_TTY", "x")])
            ),
            CLI_SSH
        );
    }

    #[test]
    fn a_kept_choice_wins_until_the_flag_changes_it() {
        let ssh = vars(&[("SSH_TTY", "/dev/pts/1")]);
        // Chosen at the desk, kept over SSH; chosen over SSH, kept at the desk.
        assert_eq!(choose(None, Some(TOOL), &ssh), TOOL);
        assert_eq!(choose(None, Some(CLI_SSH), &vars(&[])), CLI_SSH);
        // The flag changes it.
        assert_eq!(
            choose(Some(McpSignInFlag::Cli), Some(TOOL), &vars(&[])),
            McpChoice {
                sign_in: McpSignIn::Cli,
                why: Why::Flag
            }
        );
        assert_eq!(
            choose(Some(McpSignInFlag::Tool), Some(CLI_SSH), &ssh),
            McpChoice {
                sign_in: McpSignIn::Tool,
                why: Why::Flag
            }
        );
        // A key wins over a kept choice and the flag, and isn't kept.
        let key = vars(&[("SEKISHO_KEY", "sek_a_b")]);
        let now = choose(Some(McpSignInFlag::Tool), Some(TOOL), &key);
        assert_eq!(now.sign_in, McpSignIn::Cli);
        assert_eq!(to_keep(now, Some(TOOL)), TOOL);
        assert_eq!(to_keep(now, None), now);
        // A key's record is no choice: `auto` decides after it.
        assert_eq!(choose(None, Some(now), &vars(&[])), TOOL);
    }

    #[test]
    fn the_flag_is_auto_tool_or_cli() {
        assert_eq!(McpSignInFlag::parse("auto"), Some(McpSignInFlag::Auto));
        assert_eq!(McpSignInFlag::parse("cli"), Some(McpSignInFlag::Cli));
        assert_eq!(McpSignInFlag::parse("tool"), Some(McpSignInFlag::Tool));
        assert_eq!(McpSignInFlag::parse("browser"), None);
    }

    #[test]
    fn it_says_how_and_why() {
        assert_eq!(
            CLI_SSH.to_string(),
            "through `sekisho mcp`, since this is an SSH session"
        );
        assert_eq!(
            serde_json::to_value(CLI_SSH).unwrap(),
            serde_json::json!({"sign_in": "cli", "why": "ssh"})
        );
    }
}
