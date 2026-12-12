//! A small JSON Schema subset for command arguments: `type` (a name or a list of names),
//! `properties`, `required`, `items`, `enum`. Unknown keywords are ignored and extra properties
//! are allowed, so a schema only ever narrows what it names.

use crate::Json;

fn type_ok(t: &str, v: &Json) -> bool {
    match (t, v) {
        ("object", Json::Obj(_)) | ("array", Json::Arr(_)) | ("string", Json::Str(_)) | ("boolean", Json::Bool(_)) | ("null", Json::Null) => true,
        ("number", Json::Num(_)) => true,
        ("integer", Json::Num(n)) => n.fract() == 0.0,
        _ => false,
    }
}

/// `Ok` when `v` fits `schema`; the error names the first path that does not.
pub fn validate(schema: &Json, v: &Json) -> Result<(), String> {
    check(schema, v, "args")
}

fn check(schema: &Json, v: &Json, path: &str) -> Result<(), String> {
    match schema.get("type") {
        Some(Json::Str(t)) if !type_ok(t, v) => return Err(format!("{path}: expected {t}")),
        Some(Json::Arr(ts)) => {
            let names: Vec<&str> = ts.iter().filter_map(|t| if let Json::Str(s) = t { Some(s.as_str()) } else { None }).collect();
            if !names.iter().any(|t| type_ok(t, v)) {
                return Err(format!("{path}: expected {}", names.join(" or ")));
            }
        }
        _ => {}
    }
    if let Some(Json::Arr(allowed)) = schema.get("enum") {
        if !allowed.contains(v) {
            return Err(format!("{path}: not one of {}", Json::Arr(allowed.clone()).dump()));
        }
    }
    if let Json::Obj(fields) = v {
        if let Some(Json::Arr(req)) = schema.get("required") {
            for r in req {
                if let Json::Str(k) = r {
                    if !fields.iter().any(|(n, _)| n == k) {
                        return Err(format!("{path}.{k}: required"));
                    }
                }
            }
        }
        if let Some(Json::Obj(props)) = schema.get("properties") {
            for (k, s) in props {
                if let Some(x) = v.get(k) {
                    check(s, x, &format!("{path}.{k}"))?;
                }
            }
        }
    }
    if let (Json::Arr(items), Some(s)) = (v, schema.get("items")) {
        for (i, x) in items.iter().enumerate() {
            check(s, x, &format!("{path}[{i}]"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subset_checks() {
        let s = Json::parse(
            r#"{"type":"object","required":["slot"],"properties":{"slot":{"type":"integer"},"phase":{"type":"string","enum":["drop","steal"]},
               "lobby":{"type":["string","number"]},"players":{"type":"array","items":{"type":"integer"}}}}"#,
        )
        .unwrap();
        let ok = |t: &str| validate(&s, &Json::parse(t).unwrap());
        assert!(ok(r#"{"slot":1,"phase":"drop","lobby":"0x1","players":[1,3],"extra":true}"#).is_ok());
        assert!(ok(r#"{"slot":1,"lobby":5}"#).is_ok());
        assert_eq!(ok(r#"{}"#).unwrap_err(), "args.slot: required");
        assert!(ok(r#"{"slot":1.5}"#).is_err());
        assert!(ok(r#"{"slot":1,"phase":"burn"}"#).is_err());
        assert!(ok(r#"{"slot":1,"lobby":true}"#).is_err());
        assert_eq!(ok(r#"{"slot":1,"players":[1,"x"]}"#).unwrap_err(), "args.players[1]: expected integer");
        assert!(ok("[]").is_err());
    }
}
