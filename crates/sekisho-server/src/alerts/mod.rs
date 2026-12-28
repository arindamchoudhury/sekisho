//! Webhooks: what is sent to an endpoint, how it is signed ([`sign`]) and how
//! it gets there ([`deliver`]).

pub mod deliver;
pub mod sign;

use sekisho_store::webhooks::{EventType, Message, WebhookFormat};
use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;

/// The body of `message` in its endpoint's format. A person's name is in it
/// only when the endpoint asks for names.
pub fn body(message: &Message) -> Value {
    let person = message
        .person_name
        .as_deref()
        .filter(|_| message.include_person_names);
    match message.format {
        WebhookFormat::Standard => {
            let mut data = message.data.clone();
            if let (Some(person), Some(data)) = (person, data.as_object_mut()) {
                data.insert("person".to_owned(), json!(person));
            }
            json!({
                "type": message.event_type.as_str(),
                "timestamp": message.occurred_at.format(&Rfc3339).unwrap_or_default(),
                "data": data,
            })
        }
        WebhookFormat::Chat => json!({ "text": chat_text(&line(message, person)) }),
        WebhookFormat::Teams => json!({
            "type": "message",
            "attachments": [{
                "contentType": "application/vnd.microsoft.card.adaptive",
                "contentUrl": null,
                "content": {
                    "$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
                    "type": "AdaptiveCard",
                    "version": "1.2",
                    // A text run reads no Markdown, so a name can't be a link.
                    "body": [{
                        "type": "RichTextBlock",
                        "inlines": [{ "type": "TextRun", "text": line(message, person) }],
                    }],
                },
            }],
        }),
    }
}

/// What a person reads, on one line whatever the names in it hold.
fn line(message: &Message, person: Option<&str>) -> String {
    let mut line = match message.event_type {
        EventType::Test => format!("Test of the Sekisho webhook \"{}\"", message.endpoint_name),
        other => format!("Sekisho alert: {}", other.as_str()),
    };
    if let Some(person) = person {
        line.push_str(&format!(" ({person})"));
    }
    line.chars()
        .map(|c| match c {
            // Unicode's own line and paragraph ends aren't control characters.
            '\u{2028}' | '\u{2029}' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect()
}

/// `line` for a chat tool, where a name could call the channel or be a link.
/// The first three characters are Slack's and Google Chat's marks. The last
/// two are Mattermost's, broken by a zero-width space, which no tool shows.
/// Every line sent to one passes here.
fn chat_text(line: &str) -> String {
    line.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('@', "@\u{200b}")
        .replace("](", "]\u{200b}(")
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    fn message(format: WebhookFormat) -> Message {
        Message {
            endpoint_name: "Ops".to_owned(),
            format,
            include_person_names: false,
            event_type: EventType::Test,
            data: json!({ "webhook": "Ops" }),
            person_name: Some("Ada <Lovelace>".to_owned()),
            occurred_at: datetime!(2026-12-28 09:30:00 UTC),
        }
    }

    fn line_of(body: &Value) -> &str {
        body["attachments"][0]["content"]["body"][0]["inlines"][0]["text"]
            .as_str()
            .unwrap()
    }

    #[test]
    fn a_standard_body_has_the_type_the_time_and_the_data() {
        let mut message = message(WebhookFormat::Standard);
        let mut expected = json!({
            "type": "webhook.test",
            "timestamp": "2026-12-28T09:30:00Z",
            "data": { "webhook": "Ops" },
        });
        assert_eq!(body(&message), expected);
        message.include_person_names = true;
        expected["data"]["person"] = json!("Ada <Lovelace>");
        assert_eq!(body(&message), expected);
        message.person_name = None;
        expected["data"].as_object_mut().unwrap().remove("person");
        assert_eq!(body(&message), expected);
    }

    #[test]
    fn a_chat_body_is_one_text_that_calls_nobody() {
        let mut message = message(WebhookFormat::Chat);
        message.endpoint_name = "<!channel> <https://x|y>\r\n& more\u{2028}".to_owned();
        let sent = body(&message);
        assert_eq!(sent.as_object().unwrap().len(), 1, "{sent}");
        assert_eq!(
            sent["text"],
            "Test of the Sekisho webhook \
             \"&lt;!channel&gt; &lt;https://x|y&gt;  &amp; more \""
        );
        message.include_person_names = true;
        let sent = body(&message);
        let text = sent["text"].as_str().unwrap();
        assert!(text.ends_with(" (Ada &lt;Lovelace&gt;)"), "{text}");
        assert!(!text.contains(['<', '>', '\n', '\r']), "{text}");
        // Mattermost's own marks: `text` is Markdown there.
        message.endpoint_name = "@channel [Sign in](https://x)".to_owned();
        message.person_name = Some("@here [Ada](https://y)".to_owned());
        let sent = body(&message);
        let text = sent["text"].as_str().unwrap();
        for mark in ["@channel", "@here", "]("] {
            assert!(!text.contains(mark), "{text}");
        }
        let shown = text.replace('\u{200b}', "");
        assert_eq!(
            shown,
            "Test of the Sekisho webhook \"@channel [Sign in](https://x)\" \
             (@here [Ada](https://y))"
        );
    }

    #[test]
    fn a_teams_body_is_a_card_with_one_text_run() {
        let mut message = message(WebhookFormat::Teams);
        let line = "Test of the Sekisho webhook \"Ops\"";
        assert_eq!(
            body(&message),
            json!({
                "type": "message",
                "attachments": [{
                    "contentType": "application/vnd.microsoft.card.adaptive",
                    "contentUrl": null,
                    "content": {
                        "$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
                        "type": "AdaptiveCard",
                        "version": "1.2",
                        "body": [{
                            "type": "RichTextBlock",
                            "inlines": [{ "type": "TextRun", "text": line }],
                        }],
                    },
                }],
            })
        );
        // A text run reads no markup, so nothing is escaped for it.
        message.endpoint_name = "<!channel> <https://x|y>\n[a](b)".to_owned();
        let sent = body(&message);
        assert_eq!(
            line_of(&sent),
            "Test of the Sekisho webhook \"<!channel> <https://x|y> [a](b)\""
        );
        message.include_person_names = true;
        assert!(line_of(&body(&message)).ends_with(" (Ada <Lovelace>)"));
    }

    #[test]
    fn every_type_has_a_line() {
        for event_type in EventType::CHOICES {
            let mut message = message(WebhookFormat::Chat);
            message.event_type = event_type;
            let sent = body(&message);
            let text = sent["text"].as_str().unwrap();
            assert!(text.contains(event_type.as_str()), "{text}");
        }
    }
}
