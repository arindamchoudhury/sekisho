//! The other models a request names besides `model` (D393): a list to fall
//! back on, a tool the provider runs with a model of its own. The gateway
//! sends what the body says of them in [`FIELDS_HEADER`]; this reads it.
//!
//! Every rule fails closed: a field that names a model gives it to the
//! caller to check, one that may run a model without saying which is
//! [`FieldsRefusal::Hidden`], and a header that isn't there or can't be read
//! is [`FieldsRefusal::Unreadable`]. A tool type Sekisho doesn't know passes
//! unless it names a model: coding tools send new ones all the time.

use axum::http::HeaderMap;
use base64::Engine as _;
use sekisho_core::request_fields::{FIELDS_HEADER, GUARDED_KEYS, TOOL_KEYS};
use serde::Deserialize;
use serde_json::{Map, Value};

/// A model the request names besides `model`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecondModel {
    pub name: String,
    /// Where the request names it.
    pub place: Place,
}

/// A field of the request, or a tool of it by its type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Field(&'static str),
    Tool(String),
}

impl Place {
    /// As a refusal's message names it. Claude Code sends a request again
    /// without its advisor when a refusal has `Input tag '<type>'` in it.
    pub fn described(&self) -> String {
        match self {
            Place::Field(name) => format!("`{name}`"),
            Place::Tool(kind) if kind.is_empty() => "A tool without a type".to_owned(),
            Place::Tool(kind) => format!("Input tag '{kind}' (a tool's type)"),
        }
    }
}

/// Why the fields can't be checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldsRefusal {
    /// No header, more than one, or one that isn't what the gateway sends.
    Unreadable,
    /// A guarded key in another spelling, as the client wrote it.
    Respelled(String),
    /// A model may run that the request doesn't name.
    Hidden(Place),
}

#[derive(Deserialize)]
struct Fields {
    keys: Vec<String>,
    models: Value,
    fallbacks: Value,
    preset: Value,
    tools: Value,
    input_tools: Value,
    message_tools: Value,
}

/// Every model the request names besides `model`.
pub fn second_models(headers: &HeaderMap) -> Result<Vec<SecondModel>, FieldsRefusal> {
    let fields = read(headers).ok_or(FieldsRefusal::Unreadable)?;
    respelled(fields.keys.iter(), &GUARDED_KEYS)?;
    let mut found = Vec::new();
    // DeepInfra ignores `model` when there is one; OpenRouter tries each.
    names(&fields.models, &Place::Field("models"), &mut found)?;
    // Anthropic and OpenRouter: `[{"model": …}]`, or `"default"`, where the
    // provider picks.
    let place = Place::Field("fallbacks");
    for fallback in list(&fields.fallbacks, &place)? {
        if let Some(fallback) = fallback.as_object() {
            respelled(fallback.keys(), &["model"])?;
        }
        name(fallback.get("model"), &place, &mut found)?;
    }
    // OpenRouter: a setting stored there, which can name any model.
    if !fields.preset.is_null() {
        return Err(FieldsRefusal::Hidden(Place::Field("preset")));
    }
    for tools in [&fields.tools, &fields.input_tools, &fields.message_tools] {
        tools_models(tools, &mut found)?;
    }
    Ok(found)
}

/// What a list of tools names, or a list of such lists; nothing for null.
fn tools_models(tools: &Value, found: &mut Vec<SecondModel>) -> Result<(), FieldsRefusal> {
    let place = Place::Field("tools");
    for tool in list(tools, &place)? {
        match tool {
            Value::Object(tool) => tool_models(tool, found)?,
            Value::Array(_) => tools_models(tool, found)?,
            _ => return Err(FieldsRefusal::Hidden(place)),
        }
    }
    Ok(())
}

fn read(headers: &HeaderMap) -> Option<Fields> {
    let mut values = headers.get_all(FIELDS_HEADER).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    let json = base64::engine::general_purpose::STANDARD
        .decode(value.as_bytes())
        .ok()?;
    let value: Value = serde_json::from_slice(&json).ok()?;
    // A struct would read a list too.
    value.is_object().then_some(())?;
    serde_json::from_value(value).ok()
}

/// Refuses a key that is one of `exact` but for its case, as Go compares them:
/// `ſ` (U+017F) is an `s` and the Kelvin sign a `k`.
fn respelled<'a>(
    mut keys: impl Iterator<Item = &'a String>,
    exact: &[&str],
) -> Result<(), FieldsRefusal> {
    let is_respelled = |key: &&String| {
        let folded = key.to_lowercase().replace('\u{17f}', "s");
        !exact.contains(&key.as_str()) && exact.contains(&folded.as_str())
    };
    match keys.find(is_respelled) {
        Some(key) => Err(FieldsRefusal::Respelled(key.clone())),
        None => Ok(()),
    }
}

/// What a tool names, and whether it must name one.
fn tool_models(
    tool: &Map<String, Value>,
    found: &mut Vec<SecondModel>,
) -> Result<(), FieldsRefusal> {
    respelled(tool.keys(), &TOOL_KEYS)?;
    let kind = tool.get("type").and_then(Value::as_str).unwrap_or_default();
    let place = Place::Tool(kind.to_owned());
    let top = given(tool, "model");
    if let Some(model) = top {
        name(Some(model), &place, found)?;
    }
    // OpenRouter's own tools take theirs in `parameters`, and some take tools
    // for the model they run. Elsewhere that is a function's schema.
    let none = Map::new();
    let mut parameters = &none;
    if kind.starts_with("openrouter:")
        && let Some(own) = given(tool, "parameters")
    {
        parameters = own
            .as_object()
            .ok_or_else(|| FieldsRefusal::Hidden(place.clone()))?;
        respelled(parameters.keys(), &["model", "analysis_models", "tools"])?;
        if let Some(model) = given(parameters, "model") {
            name(Some(model), &place, found)?;
        }
        if let Some(models) = given(parameters, "analysis_models") {
            names(models, &place, found)?;
        }
        if let Some(tools) = given(parameters, "tools") {
            tools_models(tools, found)?;
        }
    }
    // OpenAI's image tool: the model that writes an SVG.
    let svg = given(tool, "svg");
    if let Some(svg) = svg {
        if let Some(svg) = svg.as_object() {
            respelled(svg.keys(), &["model"])?;
        }
        name(svg.get("model"), &place, found)?;
    }
    let unnamed = match kind {
        "image_generation" => {
            let writes_svg = tool.get("output_format").is_some_and(|f| f == "svg");
            top.is_none() || (writes_svg && svg.is_none())
        }
        // A `model` beside `parameters` isn't OpenRouter's, so it says nothing
        // of what runs.
        "openrouter:image_generation" | "openrouter:advisor" => {
            given(parameters, "model").is_none()
        }
        // Its `model` is the request's own unless given; these have a default.
        "openrouter:fusion" => given(parameters, "analysis_models")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty),
        kind => kind.starts_with("advisor_") && top.is_none(),
    };
    if unnamed {
        return Err(FieldsRefusal::Hidden(place));
    }
    Ok(())
}

/// A field that is there and isn't null.
fn given<'a>(object: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    object.get(key).filter(|value| !value.is_null())
}

/// The items of a list; none for null.
fn list<'a>(value: &'a Value, place: &Place) -> Result<&'a [Value], FieldsRefusal> {
    match value {
        Value::Null => Ok(&[]),
        Value::Array(items) => Ok(items),
        _ => Err(FieldsRefusal::Hidden(place.clone())),
    }
}

/// A list of names.
fn names(value: &Value, place: &Place, found: &mut Vec<SecondModel>) -> Result<(), FieldsRefusal> {
    for item in list(value, place)? {
        name(Some(item), place, found)?;
    }
    Ok(())
}

/// One name, which must be there and be text.
fn name(
    value: Option<&Value>,
    place: &Place,
    found: &mut Vec<SecondModel>,
) -> Result<(), FieldsRefusal> {
    let Some(Value::String(name)) = value else {
        return Err(FieldsRefusal::Hidden(place.clone()));
    };
    found.push(SecondModel {
        name: name.clone(),
        place: place.clone(),
    });
    Ok(())
}
