//! Sekisho's domain types. Pure values and rules, no IO.

pub mod access;
pub mod agents;
pub mod audit;
pub mod audit_keys;
pub mod caller_token;
pub mod catalog;
pub mod client_address;
pub mod coding_tool;
pub mod delegated_token;
pub mod formats;
pub mod hidden_chars;
pub mod key_limits;
pub mod keys;
pub mod mac;
pub mod money;
pub mod names;
pub mod presets;
pub mod pricing;
pub mod request_fields;
pub mod routes;
pub mod secret;
pub mod secret_box;
pub mod semconv;
pub mod session_token;
pub mod subject_token;
pub mod tool_defs;
pub mod window;

/// The header a coding tool names itself in on each model call (D227):
/// `sekisho use` writes it where the tool takes headers, and `sekisho
/// run`'s proxy adds it for the rest. Its value is the tool's adapter name
/// (`claude-code`, `gemini-cli`, …). It is the client's own, so it is for
/// reports only (D228), and the gateway removes it before the provider.
pub const TOOL_HEADER: &str = "x-sekisho-tool";

/// The headers the gateway and the `extAuthz` hook share (plan 6). The
/// gateway adds [`PEER_HEADER`], its own peer's address (D277), to the hook
/// request. The hook answers [`TOOL_HEADER`], [`TOOL_VERSION_HEADER`] and
/// [`SESSION_HEADER`] to the gateway's metadata (D228), and for a model
/// route's record of the call (D364) the cleaned User-Agent, the trace ID and
/// the person the caller acts for. A client's own copy of any of them never
/// goes upstream.
pub const PEER_HEADER: &str = "x-sekisho-peer";
pub const TOOL_VERSION_HEADER: &str = "x-sekisho-tool-version";
pub const SESSION_HEADER: &str = "x-sekisho-session";
pub const USER_AGENT_HEADER: &str = "x-sekisho-user-agent";
pub const TRACE_HEADER: &str = "x-sekisho-trace";
pub const ON_BEHALF_OF_HEADER: &str = "x-sekisho-on-behalf-of";

/// A call's request ID (plan 6). `extAuthz` answers an agent call's in it, for
/// the route's metadata (D372), and the public MCP route hands a tool call's
/// to Sekisho's own MCP server in it (D373). No other server, no agent and no
/// provider gets it, and a client's own copy is never read.
pub const REQUEST_HEADER: &str = "x-sekisho-request";

/// The name of Sekisho's own server on each environment's MCP endpoint.
pub const OWN_MCP_SERVER: &str = "sekisho";
