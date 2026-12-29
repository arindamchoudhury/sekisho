//! What the gateway tells the hook about a model request's body
//! ([`sekisho_core::request_fields`]), for tests that call the hook without a
//! gateway.

use base64::Engine as _;
use serde_json::{Value, json};

/// The header's value for a body with a `model` and none of the other guarded
/// fields: base64 of
/// `{"keys":["model"],"models":null,"fallbacks":null,"preset":null,"tools":null,"input_tools":[],"message_tools":[]}`.
pub const ONLY_MODEL: &str = "eyJrZXlzIjpbIm1vZGVsIl0sIm1vZGVscyI6bnVsbCwiZmFsbGJhY2tzIjpudWxsLCJwcmVzZXQiOm51bGwsInRvb2xzIjpudWxsLCJpbnB1dF90b29scyI6W10sIm1lc3NhZ2VfdG9vbHMiOltdfQ==";

/// The header's value for `fields`, laid over a body with a `model` alone.
pub fn encoded(fields: Value) -> String {
    let mut all = json!({
        "keys": ["model"], "models": null, "fallbacks": null, "preset": null, "tools": null,
        "input_tools": [], "message_tools": [],
    });
    for (key, value) in fields.as_object().expect("an object") {
        all[key] = value.clone();
    }
    base64::engine::general_purpose::STANDARD.encode(all.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_model_is_what_encoded_lays_fields_over() {
        let read = |text: &str| -> Value {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(text)
                .unwrap();
            serde_json::from_slice(&bytes).unwrap()
        };
        assert_eq!(read(ONLY_MODEL), read(&encoded(json!({}))));
    }
}
