//! The coding tool a request came from (D226–D229): its name, version and
//! session, as the hooks read them from a request's headers.

use crate::audit::{ID_MAX, USER_AGENT_MAX};

/// A coding tool, by the adapter names of `sekisho use` (plan 4). `Other` is
/// a tool header with a value Sekisho doesn't know, `Unknown` is no header.
/// The client wrote it, so it is for reports only (D228).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolName {
    ClaudeCode,
    Codex,
    GeminiCli,
    QwenCode,
    Opencode,
    KiloCli,
    Pi,
    CopilotCli,
    Other,
    Unknown,
}

impl ToolName {
    pub const ALL: [ToolName; 10] = [
        ToolName::ClaudeCode,
        ToolName::Codex,
        ToolName::GeminiCli,
        ToolName::QwenCode,
        ToolName::Opencode,
        ToolName::KiloCli,
        ToolName::Pi,
        ToolName::CopilotCli,
        ToolName::Other,
        ToolName::Unknown,
    ];

    /// The adapter's name, `other` or `unknown`.
    pub fn as_str(self) -> &'static str {
        match self {
            ToolName::ClaudeCode => "claude-code",
            ToolName::Codex => "codex",
            ToolName::GeminiCli => "gemini-cli",
            ToolName::QwenCode => "qwen-code",
            ToolName::Opencode => "opencode",
            ToolName::KiloCli => "kilo-cli",
            ToolName::Pi => "pi",
            ToolName::CopilotCli => "copilot-cli",
            ToolName::Other => "other",
            ToolName::Unknown => "unknown",
        }
    }
}

/// What a request says about the tool that made it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolInfo {
    pub name: ToolName,
    /// Read from that tool's User-Agent, at most 32 characters.
    pub version: Option<String>,
    /// The tool's own session ID, where it sends one, at most 128 characters.
    pub session: Option<String>,
}

/// The longest version read from a User-Agent.
const VERSION_MAX: usize = 32;

impl ToolName {
    /// The `x-sekisho-tool` header's value: the adapter's name exactly,
    /// `other` for any other value, `unknown` for no header.
    fn of_header(value: Option<&str>) -> Self {
        let Some(value) = value else {
            return ToolName::Unknown;
        };
        ToolName::ALL
            .into_iter()
            .filter(|tool| !matches!(tool, ToolName::Other | ToolName::Unknown))
            .find(|tool| tool.as_str() == value)
            .unwrap_or(ToolName::Other)
    }

    /// A name this crate wrote ([`as_str`](Self::as_str)), read back: `other`
    /// and `unknown` too, `None` for anything else.
    pub fn parse(name: &str) -> Option<Self> {
        ToolName::ALL.into_iter().find(|tool| tool.as_str() == name)
    }

    /// The version in the product token (up to the first space) of this
    /// tool's User-Agent, by the tool's own pattern. A User-Agent alone
    /// names no tool: Qwen Code says `claude-cli`.
    fn version_in(self, user_agent: &str) -> Option<&str> {
        let product = user_agent.split(' ').next()?;
        let parts: Vec<&str> = product.split('/').collect();
        match (self, parts.as_slice()) {
            (ToolName::ClaudeCode | ToolName::QwenCode, ["claude-cli", version])
            | (ToolName::QwenCode, ["QwenCode", version])
            // `codex exec`, the TUI, and the name Codex starts with (D228).
            | (ToolName::Codex, ["codex_cli_rs" | "codex_exec" | "codex-tui", version])
            | (ToolName::GeminiCli, ["GeminiCLI", version, ..])
            | (ToolName::Opencode, ["opencode", _, version, _])
            | (ToolName::KiloCli, ["kilo", version])
            // Kilo CLI is OpenCode's fork and sends its form elsewhere.
            | (ToolName::KiloCli, ["kilo" | "opencode", _, version, _]) => Some(version),
            _ => None,
        }
    }
}

/// What a request says about the tool that made it (D227, D228), from the
/// `x-sekisho-tool` header, the User-Agent, and Claude Code's
/// (`x-claude-code-session-id`) and Codex's (`session-id`) session headers.
/// A version or session that isn't well formed is left out, never cut. The
/// client wrote all of it: it is for reports, and decides nothing.
pub fn parse_tool(
    tool_header: Option<&str>,
    user_agent: Option<&str>,
    claude_session: Option<&str>,
    codex_session: Option<&str>,
) -> ToolInfo {
    let name = ToolName::of_header(tool_header);
    let version = user_agent
        .and_then(|value| name.version_in(value))
        .filter(|version| {
            (1..=VERSION_MAX).contains(&version.len())
                && version
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
        })
        .map(str::to_owned);
    let session = [claude_session, codex_session]
        .into_iter()
        .flatten()
        .find(|id| (1..=ID_MAX).contains(&id.len()) && id.bytes().all(printable))
        .map(str::to_owned);
    ToolInfo {
        name,
        version,
        session,
    }
}

/// A User-Agent as the audit keeps it (D229): its printable ASCII, at most
/// 256 characters.
pub fn clean_user_agent(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii() && printable(*c as u8))
        .take(USER_AGENT_MAX)
        .collect()
}

/// A space or a visible ASCII character.
fn printable(byte: u8) -> bool {
    (b' '..=b'~').contains(&byte)
}
