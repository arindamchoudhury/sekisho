//! The fields of a model request that say which model runs (D393). The
//! gateway reads them from the body and sends them to the `extAuthz` hook in
//! one header; the hook decides. Both take the names from here.

/// The header: base64 of a JSON object with `keys` (the body's keys that spell
/// a [`GUARDED_KEYS`] name in any case, as sent), `models`, `fallbacks`,
/// `preset` and `tools` (`null` for one the body doesn't have), and two lists
/// of lists: `input_tools`, the tools in a Responses request's `input` items,
/// and `message_tools`, those an Anthropic message adds. Each holds the tools
/// that aren't a client's own functions, with their [`TOOL_KEYS`] only. No
/// header means the gateway couldn't read the body as JSON, or has a config
/// from before this header.
pub const FIELDS_HEADER: &str = "x-sekisho-fields";

/// The body's fields the gateway or Sekisho goes by. A provider written in Go
/// reads `Model` as `model`, so another spelling of one of these is refused.
pub const GUARDED_KEYS: [&str; 9] = [
    "model",
    "models",
    "fallbacks",
    "preset",
    "stream",
    "stream_options",
    "tools",
    "input",
    "messages",
];

/// The fields of a tool that can name a model, and its type.
pub const TOOL_KEYS: [&str; 5] = ["type", "model", "svg", "parameters", "output_format"];

/// The types of a client's own tools, which no provider runs. A name in one's
/// schema is the client's, so `model` may be a property there.
pub const CLIENT_TOOLS: [&str; 3] = ["function", "custom", "namespace"];
