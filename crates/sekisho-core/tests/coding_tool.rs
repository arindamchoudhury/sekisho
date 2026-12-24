//! Reading the coding tool from a request's headers (D227, D228, D229).

use sekisho_core::coding_tool::{ToolInfo, ToolName, clean_user_agent, parse_tool};

fn parse(header: &str, user_agent: &str) -> ToolInfo {
    parse_tool(Some(header), Some(user_agent), None, None)
}

/// Each tool's User-Agent, as it sends it to a custom base URL.
#[test]
fn each_tool_gives_its_version_from_its_own_user_agent() {
    for (tool, user_agent, name, version) in [
        (
            "claude-code",
            "claude-cli/2.1.341 (external, cli)",
            ToolName::ClaudeCode,
            Some("2.1.341"),
        ),
        (
            "codex",
            "codex_cli_rs/0.145.0 (Ubuntu 24.04; x86_64) xterm-256color",
            ToolName::Codex,
            Some("0.145.0"),
        ),
        // `codex exec` and the TUI name themselves instead.
        (
            "codex",
            "codex_exec/0.169.0 (Debian 13.0.0; x86_64) unknown (codex_exec; 0.169.0)",
            ToolName::Codex,
            Some("0.169.0"),
        ),
        (
            "codex",
            "codex-tui/0.169.0 (Ubuntu 24.04; x86_64) xterm-256color",
            ToolName::Codex,
            Some("0.169.0"),
        ),
        (
            "gemini-cli",
            "GeminiCLI/0.52.0/gemini-2.5-pro (linux; x64; terminal)",
            ToolName::GeminiCli,
            Some("0.52.0"),
        ),
        // Qwen Code says it is Claude Code's CLI to a custom base URL, and
        // gives its own version there.
        (
            "qwen-code",
            "claude-cli/0.6.1 (external, cli)",
            ToolName::QwenCode,
            Some("0.6.1"),
        ),
        // Its own name, on its OpenAI path.
        (
            "qwen-code",
            "QwenCode/0.6.1 (linux; x64)",
            ToolName::QwenCode,
            Some("0.6.1"),
        ),
        (
            "opencode",
            "opencode/latest/1.3.0/cli",
            ToolName::Opencode,
            Some("1.3.0"),
        ),
        ("kilo-cli", "kilo/7.1.2", ToolName::KiloCli, Some("7.1.2")),
        (
            "kilo-cli",
            "opencode/latest/7.1.2/cli ai-sdk/anthropic/2.0",
            ToolName::KiloCli,
            Some("7.1.2"),
        ),
        // Pi and Copilot CLI send no version of their own.
        ("pi", "claude-cli/2.1.0 (external, cli)", ToolName::Pi, None),
        ("copilot-cli", "OpenAI/JS 5.0.0", ToolName::CopilotCli, None),
    ] {
        let info = parse(tool, user_agent);
        assert_eq!(
            (info.name, info.version.as_deref()),
            (name, version),
            "{tool}: {user_agent}"
        );
    }
}

#[test]
fn a_user_agent_of_another_tool_gives_no_version() {
    for (tool, user_agent) in [
        ("codex", "claude-cli/2.1.341 (external, cli)"),
        ("claude-code", "codex_cli_rs/0.145.0 (x)"),
        ("claude-code", "codex_exec/0.169.0 (x)"),
        ("codex", "codex_other/0.169.0"),
        // The AI SDK's own, where OpenCode sets none.
        ("opencode", "ai-sdk/openai-compatible/1.0.0"),
        ("opencode", "opencode/1.3.0"),
        ("gemini-cli", "GeminiCLI"),
        ("claude-code", "claude-cli/ (external, cli)"),
        ("claude-code", "x claude-cli/2.1.341"),
    ] {
        let info = parse(tool, user_agent);
        assert_eq!(info.version, None, "{tool}: {user_agent}");
    }
    assert_eq!(
        parse_tool(Some("claude-code"), None, None, None).version,
        None
    );
}

#[test]
fn no_header_is_unknown_and_a_foreign_value_is_other() {
    let ua = Some("claude-cli/2.1.341 (external, cli)");
    let none = parse_tool(None, ua, None, None);
    assert_eq!((none.name, none.version), (ToolName::Unknown, None));
    for value in [
        "",
        "other",
        "unknown",
        "Claude-Code",
        "claude-code ",
        "cursor",
    ] {
        let info = parse_tool(Some(value), ua, None, None);
        assert_eq!(
            (info.name, info.version),
            (ToolName::Other, None),
            "{value:?}"
        );
    }
}

/// At most 32 characters of `[0-9A-Za-z.+-]`, else none: never cut.
#[test]
fn a_version_is_at_most_32_safe_characters() {
    let version = |v: &str| parse("claude-code", &format!("claude-cli/{v} (external)")).version;
    let longest = format!("1.0.0-rc.1+build.{}", "9".repeat(15));
    assert_eq!(longest.len(), 32);
    assert_eq!(version(&longest), Some(longest));
    for bad in [
        "1".repeat(33),
        "1".repeat(40),
        "1.0_0".to_owned(),
        "1.0\"0".to_owned(),
        "1.0\u{7f}".to_owned(),
        "1.0é".to_owned(),
    ] {
        assert_eq!(version(&bad), None, "{bad:?}");
    }
}

#[test]
fn a_session_comes_from_claude_codes_or_codexs_header() {
    let session = |claude: Option<&str>, codex: Option<&str>| {
        parse_tool(Some("claude-code"), None, claude, codex).session
    };
    assert_eq!(session(Some("abc-123"), None).as_deref(), Some("abc-123"));
    assert_eq!(session(None, Some("0195f")).as_deref(), Some("0195f"));
    assert_eq!(session(None, None), None);
    let longest = "a".repeat(128);
    assert_eq!(session(Some(&longest), None), Some(longest.clone()));
    for bad in [
        "a".repeat(129),
        "one\ntwo".to_owned(),
        "one\ttwo".to_owned(),
        "é".to_owned(),
        String::new(),
    ] {
        assert_eq!(session(Some(&bad), None), None, "{bad:?}");
        // A bad value doesn't hide a good one.
        assert_eq!(
            session(Some(&bad), Some("good")).as_deref(),
            Some("good"),
            "{bad:?}"
        );
    }
}

#[test]
fn a_user_agent_is_256_printable_ascii_characters() {
    assert_eq!(
        clean_user_agent("claude-cli/1.0 (a b)"),
        "claude-cli/1.0 (a b)"
    );
    assert_eq!(clean_user_agent("a\tb\nc\r\u{7f}dé"), "abcd");
    assert_eq!(clean_user_agent(&"x".repeat(300)), "x".repeat(256));
    // Cut after the others are dropped.
    let mixed = format!("\n{}", "y".repeat(300));
    assert_eq!(clean_user_agent(&mixed), "y".repeat(256));
    assert_eq!(clean_user_agent("\n"), "");
}

/// The rate-limit hook reads back the name `extAuthz` wrote: every one, and
/// nothing else.
#[test]
fn a_written_tool_name_is_read_back() {
    for tool in ToolName::ALL {
        assert_eq!(ToolName::parse(tool.as_str()), Some(tool));
    }
    for other in ["", "Codex", "codex ", "curl"] {
        assert_eq!(ToolName::parse(other), None, "{other:?}");
    }
}
