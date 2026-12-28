//! The secret params of a request never show in its answer.

use engine::App;
use rpc_kit::Request;
use serde_json::Value;

use crate::services::Services;

use super::{Found, lookup};

/// What the response to one request must not show: the paths of the params its method declares
/// secret (the use case's `SECRET_PARAMS`, plus `serverPassword` for an access that takes it) and
/// the texts their values could be quoted as, whatever the values are.
#[derive(Debug, Default)]
pub(super) struct Hidden {
    /// `firstUser.password`.
    pub(super) paths: Vec<String>,
    /// Each text a value of those params could appear as in an error: a string as received and
    /// trimmed, any other value as JSON, and every string inside an object or a list; longest
    /// first.
    pub(super) texts: Vec<String>,
}

impl Hidden {
    fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }
}

/// The [`Hidden`] of `request`.
pub(super) fn secret_values(app: &App, sv: &Services, request: &Request) -> Hidden {
    let paths: Vec<String> = match lookup(app, sv, request.method()) {
        Ok(Found::Server(m)) => m.ext().secret_params().map(str::to_string).collect(),
        Ok(Found::Engine) => app
            .rpc_method(request.method())
            .map(|m| m.ext().secret_params.clone())
            // saturate: the search found the method of the engine, so it is there
            .unwrap_or_default(),
        // saturate: a method this server does not have runs nothing, so it has no params to hide
        Err(_) => return Hidden::default(),
    };
    fn texts_of(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => {
                out.push(s.clone());
                out.push(s.trim().to_string());
            }
            Value::Array(items) => {
                out.push(v.to_string());
                items.iter().for_each(|x| texts_of(x, out));
            }
            Value::Object(map) => {
                out.push(v.to_string());
                map.values().for_each(|x| texts_of(x, out));
            }
            Value::Number(_) | Value::Bool(_) => out.push(v.to_string()),
            Value::Null => {}
        }
    }
    let mut texts = Vec::new();
    for path in &paths {
        if let Some(v) = path
            .split('.')
            .try_fold(request.params(), |v, key| v.get(key))
        {
            texts_of(v, &mut texts);
        }
    }
    texts.retain(|t| !t.is_empty());
    texts.sort_by_key(|t| std::cmp::Reverse(t.len()));
    texts.dedup();
    Hidden { paths, texts }
}

/// Removes the values of the request's secret params from the error of `response`, by param path. A
/// message for the field of such a param (`data.messages[].field`) keeps no quote but the field
/// name: every «…» after the first becomes `«***»`, whatever the value was (a number, an object, a
/// string with spaces), and the same message is replaced in the error text too. Then any value text
/// ([`Hidden::texts`]) found anywhere in the error, quoted or as a whole string, becomes `***`. The
/// result is not touched: a use case never returns what it was given as a secret.
pub(super) fn hide_secrets(response: &mut Value, hidden: &Hidden) {
    /// `message` with every «…» after the first (which is the field name) replaced by `«***»`.
    fn unquoted(message: &str) -> String {
        let mut out = String::with_capacity(message.len());
        let mut quotes = 0;
        let mut inside = false;
        for c in message.chars() {
            match c {
                '«' => {
                    quotes += 1;
                    inside = true;
                    out.push(c);
                    if quotes > 1 {
                        out.push_str("***");
                    }
                }
                '»' => {
                    inside = false;
                    out.push(c);
                }
                _ if inside && quotes > 1 => {}
                _ => out.push(c),
            }
        }
        out
    }
    /// A field of a message (`rows[2].password`) as a path of the params (`rows.password`).
    fn path_of(field: &str) -> String {
        let mut out = String::with_capacity(field.len());
        let mut index = false;
        for c in field.chars() {
            match c {
                '[' => index = true,
                ']' => index = false,
                _ if index => {}
                _ => out.push(c),
            }
        }
        out
    }
    fn hide(v: &mut Value, texts: &[String]) {
        match v {
            Value::String(s) => {
                for t in texts {
                    if s == t || s.trim() == t {
                        "***".clone_into(s);
                    } else {
                        let quoted = format!("«{t}»");
                        if s.contains(&quoted) {
                            *s = s.replace(&quoted, "«***»");
                        }
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|x| hide(x, texts)),
            Value::Object(map) => map.values_mut().for_each(|x| hide(x, texts)),
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }
    if hidden.is_empty() {
        return;
    }
    let Some(error) = response.get_mut("error") else {
        return;
    };
    // The field messages of the secret params, matched by path.
    let mut replaced: Vec<(String, String)> = Vec::new();
    if let Some(Value::Array(messages)) = error.pointer_mut("/data/messages") {
        for m in messages {
            let secret = m["field"]
                .as_str()
                .is_some_and(|f| hidden.paths.contains(&path_of(f)));
            if let (true, Some(Value::String(text))) = (secret, m.get_mut("message")) {
                let clean = unquoted(text);
                replaced.push((std::mem::replace(text, clean.clone()), clean));
            }
        }
    }
    if let Some(Value::String(text)) = error.get_mut("message") {
        for (before, after) in &replaced {
            if text.contains(before.as_str()) {
                *text = text.replace(before.as_str(), after);
            }
        }
    }
    hide(error, &hidden.texts);
}
