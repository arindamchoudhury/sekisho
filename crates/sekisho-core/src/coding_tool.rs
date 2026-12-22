//! The coding tool a request came from (D226–D229): its name, version and
//! session, as the hooks read them. Here only the types; reading them from a
//! request's headers is plan 6, Task 4.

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
