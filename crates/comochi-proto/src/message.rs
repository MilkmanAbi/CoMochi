use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One call from a client to the daemon.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    /// Names the caller. References and `since` versions are kept per session,
    /// so separate agents do not disturb each other's view.
    pub session: String,
    /// One of [`crate::method`].
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

/// The daemon's answer. `content` is what the agent sees, the same text through
/// MCP and the command line.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Response {
    pub id: u64,
    pub ok: bool,
    pub content: Vec<Content>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Content {
    Text {
        text: String,
    },
    Image {
        /// Base64.
        data: String,
        #[serde(rename = "mimeType")]
        mime_type: String,
    },
}

impl Content {
    pub fn text(text: impl Into<String>) -> Self {
        Content::Text { text: text.into() }
    }
}

impl Response {
    pub fn ok(id: u64, text: impl Into<String>) -> Self {
        Response {
            id,
            ok: true,
            content: vec![Content::text(text)],
        }
    }

    pub fn error(id: u64, text: impl Into<String>) -> Self {
        Response {
            id,
            ok: false,
            content: vec![Content::text(text)],
        }
    }

    /// All text content, joined by newlines.
    pub fn joined_text(&self) -> String {
        self.content
            .iter()
            .filter_map(|c| match c {
                Content::Text { text } => Some(text.as_str()),
                Content::Image { .. } => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip_on_one_line() {
        let response = Response {
            id: 3,
            ok: true,
            content: vec![
                Content::text("two\nlines"),
                Content::Image {
                    data: "AA==".into(),
                    mime_type: "image/jpeg".into(),
                },
            ],
        };
        let line = serde_json::to_string(&response).unwrap();
        assert!(!line.contains('\n'), "{line}");
        assert_eq!(serde_json::from_str::<Response>(&line).unwrap(), response);
        assert_eq!(response.joined_text(), "two\nlines");
    }

    #[test]
    fn params_may_be_left_out() {
        let request: Request =
            serde_json::from_str(r#"{"id":1,"session":"cli","method":"apps"}"#).unwrap();
        assert!(request.params.is_null());
    }
}
