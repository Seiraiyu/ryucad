//! JSON-RPC 2.0 framing, the same for every product: newline-delimited
//! request and response lines, every error carried as `RPC_ERROR` with the
//! product's error in `data`, and an answer's raw bytes right after its
//! response line.

use ryu_doc::address::redact;
use ryu_doc::error::{Code, Error, Result};
use serde_json::{Value, json};
use std::borrow::Cow;

/// What a request answers: its JSON result and, for some requests, raw
/// bytes sent right after the response line. A result with bytes says so
/// in `binary: {encoding, length}`. A result too large to hold as a
/// `Value` tree (a whole project's rebuild report, #533) comes as `raw`
/// JSON text instead, with `result` null: the response line is written
/// around it, the same bytes a `Value` would give.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub result: Value,
    pub binary: Option<Vec<u8>>,
    pub raw: Option<Raw>,
}

/// An answer already written as JSON text.
#[derive(Clone, Debug, PartialEq)]
pub enum Raw {
    /// The result's text.
    Result(String),
    /// A failure: its code and message, and its `details` as text.
    Error {
        code: Code,
        message: String,
        details: String,
    },
}

impl Answer {
    pub fn json(result: Value) -> Answer {
        Answer {
            result,
            binary: None,
            raw: None,
        }
    }

    pub fn bytes(mut result: Value, encoding: &str, bytes: Vec<u8>) -> Answer {
        result["binary"] = json!({"encoding": encoding, "length": bytes.len()});
        Answer {
            result,
            binary: Some(bytes),
            raw: None,
        }
    }

    /// An answer whose result or failure is already JSON text.
    pub fn raw(raw: Raw) -> Answer {
        Answer {
            result: Value::Null,
            binary: None,
            raw: Some(raw),
        }
    }

    /// Whether the answer is a failure written as text: a request's
    /// failure, which settling a cancel leaves as it is (as an `Err`).
    pub fn fails(&self) -> bool {
        matches!(self.raw, Some(Raw::Error { .. }))
    }

    /// The answer with any raw text read back into `result`, or into
    /// the failure it is: for callers that read the answer, not send it.
    pub fn into_json(self) -> Result<Answer> {
        let bad = |e: serde_json::Error| Error::new(Code::Internal, format!("raw answer: {e}"));
        match self.raw {
            None => Ok(self),
            Some(Raw::Result(text)) => Ok(Answer {
                result: serde_json::from_str(&text).map_err(bad)?,
                binary: self.binary,
                raw: None,
            }),
            Some(Raw::Error {
                code,
                message,
                details,
            }) => Err(Error {
                code,
                message,
                details: serde_json::from_str(&details).map_err(bad)?,
            }),
        }
    }

    /// How many bytes follow a response line with this result.
    pub fn announced(result: &Value) -> Option<usize> {
        result
            .pointer("/binary/length")?
            .as_u64()
            .map(|n| n as usize)
    }
}

/// The JSON-RPC error code that carries every ryu error; the error's code
/// and details are in `data`.
pub const RPC_ERROR: i64 = -32000;

/// One JSON-RPC request line: `params` is left out when null.
pub fn request_line(id: u64, method: &str, params: Value) -> String {
    let mut v = json!({"jsonrpc": "2.0", "id": id, "method": method});
    if !params.is_null() {
        v["params"] = params;
    }
    v.to_string()
}

/// Parses one JSON-RPC request line into its id, and its method and
/// params for the product to read.
pub fn parse_request_line(line: &str) -> (Value, Result<(String, Option<Value>)>) {
    let v: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => {
            return (
                Value::Null,
                Err(Error::new(Code::InvalidJson, format!("bad request: {e}"))),
            );
        }
    };
    let id = v.get("id").cloned().unwrap_or(Value::Null);
    let method = match v.get("method").and_then(Value::as_str) {
        Some(m) if v.get("jsonrpc") == Some(&json!("2.0")) => m.to_owned(),
        _ => {
            let e = Error::new(Code::Usage, "not a JSON-RPC 2.0 request");
            return (id, Err(e));
        }
    };
    (id, Ok((method, v.get("params").cloned())))
}

/// One JSON-RPC response line.
pub fn rpc_response(id: Value, result: &Result<Value>) -> String {
    let line = match result {
        Ok(r) => return result_line(&id, r),
        Err(e) => {
            ryu_doc::error::details::check(e);
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": RPC_ERROR, "message": e.message, "data": e},
            })
        }
    }
    .to_string();
    said(line)
}

/// `line` as it is sent: no address in it with a credential (#2687).
pub(crate) fn said(line: String) -> String {
    if let Cow::Owned(l) = redact(&line) {
        return l;
    }
    line
}

/// The JSON-RPC response line of a result.
pub(crate) fn result_line(id: &Value, result: &Value) -> String {
    said(json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string())
}

/// In a debug build, panics where a raw error's details aren't declared.
pub(crate) fn check_raw(raw: &Raw) {
    if let Raw::Error { code, details, .. } = raw {
        ryu_doc::error::details::check_raw(*code, details);
    }
}

/// Writes one JSON-RPC response line for a raw answer, without its line
/// break: the bytes [`rpc_response`] gives for the same result or error
/// as a `Value` (keys in their sorted order, compact), written piece by
/// piece so the text is never copied.
pub fn write_raw_response(
    w: &mut impl std::io::Write,
    id: &Value,
    raw: &Raw,
) -> std::io::Result<()> {
    let id = id.to_string();
    match raw {
        Raw::Result(text) => {
            write!(w, r#"{{"id":{id},"jsonrpc":"2.0","result":"#)?;
            w.write_all(redact(text).as_bytes())?;
            w.write_all(b"}")
        }
        Raw::Error {
            code,
            message,
            details,
        } => {
            ryu_doc::error::details::check_raw(*code, details);
            let code = serde_json::to_string(code).map_err(std::io::Error::other)?;
            let message = said(Value::from(message.as_str()).to_string());
            write!(
                w,
                r#"{{"error":{{"code":{RPC_ERROR},"data":{{"code":{code},"#
            )?;
            if details != "null" {
                w.write_all(br#""details":"#)?;
                w.write_all(redact(details).as_bytes())?;
                w.write_all(b",")?;
            }
            write!(
                w,
                r#""message":{message}}},"message":{message}}},"id":{id},"jsonrpc":"2.0"}}"#
            )
        }
    }
}

/// Parses one JSON-RPC response line back into a result.
pub fn parse_rpc_response(line: &str) -> Result<Value> {
    let bad = |why: &str| Error::new(Code::Daemon, format!("bad response from the daemon: {why}"));
    let mut v: Value = serde_json::from_str(line).map_err(|e| bad(&e.to_string()))?;
    if let Some(r) = v.get_mut("result") {
        return Ok(r.take());
    }
    let data = v
        .pointer_mut("/error/data")
        .map(Value::take)
        .ok_or_else(|| bad("no result or error"))?;
    Err(serde_json::from_value(data).map_err(|e| bad(&e.to_string()))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_leave_out_null_params() {
        let v: Value =
            serde_json::from_str(&request_line(3, "daemon.status", Value::Null)).unwrap();
        assert_eq!(
            v,
            json!({"jsonrpc": "2.0", "id": 3, "method": "daemon.status"})
        );
        let line = request_line(4, "a.b", json!({"x": 1}));
        let (id, call) = parse_request_line(&line);
        assert_eq!(id, json!(4));
        assert_eq!(call.unwrap(), ("a.b".to_owned(), Some(json!({"x": 1}))));
    }

    #[test]
    fn bad_request_lines() {
        let (id, call) = parse_request_line("{");
        assert_eq!(
            (id, call.unwrap_err().code),
            (Value::Null, Code::InvalidJson)
        );
        let (id, call) = parse_request_line(r#"{"id": 1, "method": "a"}"#);
        assert_eq!((id, call.unwrap_err().code), (json!(1), Code::Usage));
    }

    #[test]
    fn errors_travel_in_data() {
        let e = Error::new(Code::NotFound, "no such thing").with("part", "p");
        let line = rpc_response(json!(7), &Err(e.clone()));
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["error"]["code"], RPC_ERROR);
        assert_eq!(parse_rpc_response(&line).unwrap_err(), e);
        let line = rpc_response(json!(8), &Ok(json!({"ok": 1})));
        assert_eq!(parse_rpc_response(&line).unwrap(), json!({"ok": 1}));
    }

    /// A raw answer's line is the line its `Value` would give, so the
    /// client can't tell them apart (#533).
    #[test]
    fn raw_answers_write_the_lines_values_do() {
        let result =
            json!({"parts": [{"b": 1.5, "a": "x\"y\u{1}é"}], "commit": "c", "warnings": []});
        let e = Error::new(Code::Conflict, "no \"such\" thing")
            .with("part", "p")
            .with("parts", json!([1, {"z": null, "y": -0.0}]));
        let bare = Error::new(Code::Cancelled, "stopped");
        for id in [json!(7), json!("a"), Value::Null] {
            let mut raw = Vec::new();
            write_raw_response(&mut raw, &id, &Raw::Result(result.to_string())).unwrap();
            assert_eq!(
                String::from_utf8(raw).unwrap(),
                rpc_response(id.clone(), &Ok(result.clone()))
            );
            for e in [&e, &bare] {
                let r = Raw::Error {
                    code: e.code,
                    message: e.message.clone(),
                    details: e.details.to_string(),
                };
                let mut raw = Vec::new();
                write_raw_response(&mut raw, &id, &r).unwrap();
                let raw = String::from_utf8(raw).unwrap();
                assert_eq!(raw, rpc_response(id.clone(), &Err(e.clone())));
                assert_eq!(Answer::raw(r).into_json().unwrap_err(), *e);
            }
        }
        let a = Answer::raw(Raw::Result(result.to_string()))
            .into_json()
            .unwrap();
        assert_eq!(a, Answer::json(result));
    }

    #[test]
    fn answers_announce_their_bytes() {
        let a = Answer::bytes(json!({}), "ryucad.mesh.1", vec![1, 2, 3]);
        assert_eq!(Answer::announced(&a.result), Some(3));
        assert_eq!(Answer::announced(&Answer::json(json!({})).result), None);
    }

    /// Every refusal is checked against its code's declared keys as it is
    /// written (design 698): a debug build panics on an undeclared key.
    #[test]
    fn a_refusal_is_checked_as_it_is_written() {
        if !cfg!(debug_assertions) || std::env::var_os(ryu_doc::error::details::RECORD).is_some() {
            return;
        }
        // Set whole, past `with`, which would refuse it first (#2848).
        let mut bad = Error::new(Code::LabelNotFound, "x");
        bad.details = json!({"colour": "red"});
        let panic =
            std::panic::catch_unwind(|| rpc_response(json!(1), &Err(bad.clone()))).unwrap_err();
        assert!(panic.downcast_ref::<String>().unwrap().contains("`colour`"));
        let raw = Raw::Error {
            code: Code::LabelNotFound,
            message: "x".into(),
            details: r#"{"colour":"red"}"#.into(),
        };
        let written = std::panic::catch_unwind(|| {
            let mut out = Vec::new();
            write_raw_response(&mut out, &json!(1), &raw)
        });
        assert!(written.is_err());
        // A declared one is written as before.
        let good = Error::new(Code::LabelNotFound, "x").with("label", "v1");
        assert!(rpc_response(json!(1), &Err(good)).contains(r#""label":"v1""#));
    }
}
