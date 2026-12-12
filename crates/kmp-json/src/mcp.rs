//! MCP (Model Context Protocol) envelope over JSON-RPC 2.0, tools only.
//!
//! Shared by the rig's stdio server (`kmp-rig mcp`, newline-delimited messages) and the loader's
//! `POST /mcp` (one JSON body per request, single JSON responses, no SSE). The caller supplies the
//! tools through [`Tools`]; this module does the method routing and the error shapes:
//!
//! - `initialize` answers with the client's protocol version when it is one we know, else ours.
//! - `ping` answers `{}`; `tools/list` and `tools/call` go to [`Tools`].
//! - Notifications (no `id`) never get a reply. A tool that ran and failed is a result with
//!   `isError: true`; JSON-RPC errors are only for protocol faults.

use crate::Json;

/// Newest first; the first entry is what we answer when the client asks for one we do not know.
pub const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

pub const PARSE_ERROR: i32 = -32700;
pub const INVALID_REQUEST: i32 = -32600;
pub const METHOD_NOT_FOUND: i32 = -32601;
pub const INVALID_PARAMS: i32 = -32602;

/// What a tool call produced. `value` is sent as the text content (and as `structuredContent`
/// when it is an object).
pub struct ToolResult {
    pub value: Json,
    pub is_error: bool,
}

impl ToolResult {
    pub fn ok(value: Json) -> ToolResult {
        ToolResult { value, is_error: false }
    }
    pub fn err(msg: impl Into<String>) -> ToolResult {
        ToolResult { value: Json::obj().with("ok", false).with("error", msg.into()), is_error: true }
    }
}

pub trait Tools {
    /// Every tool as `{name, description, inputSchema}`.
    fn list(&self) -> Vec<Json>;
    /// Runs a tool. `None` = no such tool (a JSON-RPC invalid-params error).
    fn call(&self, name: &str, args: &Json) -> Option<ToolResult>;
    /// `initialize` seen, with the client's `clientInfo.name` (for call logs).
    fn client(&self, _name: &str) {}
}

pub struct ServerInfo<'a> {
    pub name: &'a str,
    pub version: &'a str,
    pub instructions: Option<&'a str>,
}

/// MCP tool names: common clients accept `[A-Za-z0-9_-]{1,64}` only, so every other character
/// (the `.` of a namespaced command) becomes `_`.
pub fn tool_name(command: &str) -> String {
    command.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).take(64).collect()
}

pub fn error(id: Json, code: i32, msg: &str) -> Json {
    Json::obj().with("jsonrpc", "2.0").with("id", id).with("error", Json::obj().with("code", code).with("message", msg))
}

fn result(id: Json, r: Json) -> Json {
    Json::obj().with("jsonrpc", "2.0").with("id", id).with("result", r)
}

/// One message as text (a stdio line or an HTTP body). `None` = nothing to send back.
pub fn handle_text(text: &str, srv: &ServerInfo, tools: &dyn Tools) -> Option<String> {
    match Json::parse(text.trim()) {
        Ok(req) => handle(&req, srv, tools).map(|r| r.dump()),
        Err(e) => Some(error(Json::Null, PARSE_ERROR, &format!("parse error: {e}")).dump()),
    }
}

/// One parsed message. `None` for notifications and for replies sent to us.
pub fn handle(req: &Json, srv: &ServerInfo, tools: &dyn Tools) -> Option<Json> {
    let Json::Obj(_) = req else {
        // Batches were dropped from MCP in 2025-06-18; anything but an object is invalid.
        return Some(error(Json::Null, INVALID_REQUEST, "request must be a JSON object"));
    };
    let id = req.get("id").cloned();
    let Some(method) = req.str("method") else {
        // A response (result/error) from the client, or junk. Answer junk that carries an id.
        if req.get("result").is_some() || req.get("error").is_some() {
            return None;
        }
        return id.map(|id| error(id, INVALID_REQUEST, "missing method"));
    };
    let Some(id) = id else {
        return None; // notification (notifications/initialized, notifications/cancelled, ...)
    };
    if !matches!(id, Json::Str(_) | Json::Num(_)) {
        return Some(error(Json::Null, INVALID_REQUEST, "id must be a string or a number"));
    }
    if req.str("jsonrpc") != Some("2.0") {
        return Some(error(id, INVALID_REQUEST, "jsonrpc must be \"2.0\""));
    }
    let params = req.get("params").cloned().unwrap_or_else(Json::obj);
    match method {
        "initialize" => {
            let asked = params.str("protocolVersion").unwrap_or("");
            let v = PROTOCOL_VERSIONS.iter().find(|v| **v == asked).copied().unwrap_or(PROTOCOL_VERSIONS[0]);
            if let Some(n) = params.get("clientInfo").and_then(|c| c.str("name")) {
                tools.client(n);
            }
            let mut r = Json::obj()
                .with("protocolVersion", v)
                .with("capabilities", Json::obj().with("tools", Json::obj().with("listChanged", false)))
                .with("serverInfo", Json::obj().with("name", srv.name).with("version", srv.version));
            if let Some(i) = srv.instructions {
                r.set("instructions", i);
            }
            Some(result(id, r))
        }
        "ping" => Some(result(id, Json::obj())),
        "tools/list" => Some(result(id, Json::obj().with("tools", tools.list()))),
        "tools/call" => {
            let Some(name) = params.str("name") else {
                return Some(error(id, INVALID_PARAMS, "tools/call needs params.name"));
            };
            let args = match params.get("arguments") {
                None | Some(Json::Null) => Json::obj(),
                Some(a @ Json::Obj(_)) => a.clone(),
                Some(_) => return Some(error(id, INVALID_PARAMS, "arguments must be an object")),
            };
            match tools.call(name, &args) {
                None => Some(error(id, INVALID_PARAMS, &format!("unknown tool: {name}"))),
                Some(t) => {
                    let mut r = Json::obj()
                        .with("content", vec![Json::obj().with("type", "text").with("text", t.value.dump())])
                        .with("isError", t.is_error);
                    if let Json::Obj(_) = t.value {
                        r.set("structuredContent", t.value);
                    }
                    Some(result(id, r))
                }
            }
        }
        _ => Some(error(id, METHOD_NOT_FOUND, &format!("method not found: {method}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct T {
        client: RefCell<String>,
    }
    impl Tools for T {
        fn list(&self) -> Vec<Json> {
            vec![Json::obj().with("name", "echo").with("description", "d").with("inputSchema", Json::obj().with("type", "object"))]
        }
        fn call(&self, name: &str, args: &Json) -> Option<ToolResult> {
            match name {
                "echo" => Some(ToolResult::ok(args.clone())),
                "fail" => Some(ToolResult::err("nope")),
                _ => None,
            }
        }
        fn client(&self, n: &str) {
            *self.client.borrow_mut() = n.to_string();
        }
    }
    const S: ServerInfo = ServerInfo { name: "t", version: "1", instructions: None };

    fn run(t: &T, s: &str) -> Option<Json> {
        handle_text(s, &S, t).map(|r| Json::parse(&r).unwrap())
    }

    #[test]
    fn initialize_list_call_and_errors() {
        let t = T { client: RefCell::new(String::new()) };
        let r = run(&t, r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","clientInfo":{"name":"cc"}}}"#).unwrap();
        let res = r.get("result").unwrap();
        assert_eq!(res.str("protocolVersion"), Some("2025-03-26"));
        assert_eq!(r.num("id"), Some(1.0));
        assert_eq!(*t.client.borrow(), "cc");
        let r = run(&t, r#"{"jsonrpc":"2.0","id":"a","method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#).unwrap();
        assert_eq!(r.get("result").unwrap().str("protocolVersion"), Some(PROTOCOL_VERSIONS[0]));
        assert_eq!(r.str("id"), Some("a"));
        // notifications: no reply
        assert!(run(&t, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());
        let r = run(&t, r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#).unwrap();
        assert!(matches!(r.get("result").unwrap().get("tools"), Some(Json::Arr(a)) if a.len() == 1));
        let r = run(&t, r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"echo","arguments":{"x":1}}}"#).unwrap();
        let res = r.get("result").unwrap();
        assert_eq!(res.bool("isError"), Some(false));
        assert_eq!(res.get("structuredContent").unwrap().num("x"), Some(1.0));
        let r = run(&t, r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"fail"}}"#).unwrap();
        assert_eq!(r.get("result").unwrap().bool("isError"), Some(true));
        let code = |r: Json| r.get("error").and_then(|e| e.num("code")).unwrap() as i32;
        assert_eq!(code(run(&t, r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"zzz"}}"#).unwrap()), INVALID_PARAMS);
        assert_eq!(code(run(&t, r#"{"jsonrpc":"2.0","id":6,"method":"resources/list"}"#).unwrap()), METHOD_NOT_FOUND);
        assert_eq!(code(run(&t, "{nope").unwrap()), PARSE_ERROR);
        assert_eq!(code(run(&t, "[1]").unwrap()), INVALID_REQUEST);
        assert_eq!(code(run(&t, r#"{"id":7,"method":"ping"}"#).unwrap()), INVALID_REQUEST);
        assert_eq!(run(&t, r#"{"jsonrpc":"2.0","id":8,"method":"ping"}"#).unwrap().get("result"), Some(&Json::obj()));
        // a response sent to us is ignored
        assert!(run(&t, r#"{"jsonrpc":"2.0","id":9,"result":{}}"#).is_none());
    }

    #[test]
    fn tool_names_have_no_dots() {
        assert_eq!(tool_name("multiplayer.host"), "multiplayer_host");
        assert_eq!(tool_name("coop-rules.wavecalc"), "coop-rules_wavecalc");
        assert_eq!(tool_name("status"), "status");
    }
}
