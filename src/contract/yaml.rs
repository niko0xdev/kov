use crate::error::{KovError, KovResult};
use saphyr_parser::{Event, EventReceiver, Parser, ScalarStyle};
use serde::de::DeserializeOwned;
use serde_json::{Map, Number, Value};

const MAX_YAML_BYTES: usize = 2 * 1024 * 1024;
const MAX_DEPTH: usize = 32;
const MAX_NODES: usize = 50_000;

enum Frame {
    Seq(Vec<Value>),
    Map {
        map: Map<String, Value>,
        pending_key: Option<String>,
    },
}

struct StrictYamlBuilder {
    stack: Vec<Frame>,
    root: Option<Value>,
    doc_count: usize,
    node_count: usize,
    error: Option<KovError>,
}

impl StrictYamlBuilder {
    fn new() -> Self {
        Self {
            stack: Vec::new(),
            root: None,
            doc_count: 0,
            node_count: 0,
            error: None,
        }
    }

    fn fail(&mut self, code: &str, msg: impl Into<String>) {
        if self.error.is_none() {
            self.error = Some(KovError::contract_invalid(code, msg));
        }
    }

    fn bump_node(&mut self) -> bool {
        self.node_count += 1;
        if self.node_count > MAX_NODES {
            self.fail(
                "YAML_LIMIT_EXCEEDED",
                format!("YAML node count exceeds limit of {MAX_NODES}"),
            );
            return false;
        }
        true
    }

    fn push_value(&mut self, val: Value) {
        if self.error.is_some() {
            return;
        }
        match self.stack.last_mut() {
            Some(Frame::Seq(items)) => items.push(val),
            Some(Frame::Map { map, pending_key }) => {
                if let Some(key) = pending_key.take() {
                    if map.contains_key(&key) {
                        self.fail(
                            "DUPLICATE_YAML_KEY",
                            format!("duplicate YAML mapping key: '{key}'"),
                        );
                        return;
                    }
                    map.insert(key, val);
                } else {
                    self.fail(
                        "INVALID_YAML_KEY",
                        "mapping keys must be plain or quoted strings, not collections",
                    );
                }
            }
            None => {
                if self.root.is_some() {
                    self.fail("MULTIPLE_YAML_DOCUMENTS", "multiple YAML documents are forbidden");
                } else {
                    self.root = Some(val);
                }
            }
        }
    }

    fn waiting_for_map_key(&self) -> bool {
        matches!(
            self.stack.last(),
            Some(Frame::Map {
                pending_key: None,
                ..
            })
        )
    }

    fn parse_scalar(&self, raw: &str, style: ScalarStyle) -> KovResult<Value> {
        if style != ScalarStyle::Plain {
            return Ok(Value::String(raw.to_string()));
        }
        if raw.is_empty() || matches!(raw, "null" | "Null" | "NULL" | "~") {
            return Ok(Value::Null);
        }
        if matches!(raw, "true" | "True" | "TRUE") {
            return Ok(Value::Bool(true));
        }
        if matches!(raw, "false" | "False" | "FALSE") {
            return Ok(Value::Bool(false));
        }
        let lower = raw.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            ".nan" | ".inf" | "+.inf" | "-.inf" | "nan" | "inf" | "+inf" | "-inf"
        ) {
            return Err(KovError::contract_invalid(
                "NON_FINITE_NUMBER",
                format!("non-finite YAML number is forbidden: {raw}"),
            ));
        }
        if let Ok(i) = raw.parse::<i64>() {
            return Ok(Value::Number(Number::from(i)));
        }
        if let Ok(u) = raw.parse::<u64>() {
            return Ok(Value::Number(Number::from(u)));
        }
        if (raw.contains('.') || raw.contains('e') || raw.contains('E'))
            && let Ok(f) = raw.parse::<f64>()
        {
            if !f.is_finite() {
                return Err(KovError::contract_invalid(
                    "NON_FINITE_NUMBER",
                    format!("non-finite YAML float is forbidden: {raw}"),
                ));
            }
            if let Some(num) = Number::from_f64(f) {
                return Ok(Value::Number(num));
            }
        }
        Ok(Value::String(raw.to_string()))
    }
}

impl<'input> EventReceiver<'input> for StrictYamlBuilder {
    fn on_event(&mut self, ev: Event<'input>) {
        if self.error.is_some() {
            return;
        }
        match ev {
            Event::Nothing | Event::StreamStart | Event::StreamEnd | Event::DocumentEnd => {}
            Event::DocumentStart(_) => {
                self.doc_count += 1;
                if self.doc_count > 1 {
                    self.fail(
                        "MULTIPLE_YAML_DOCUMENTS",
                        "multiple YAML documents are forbidden",
                    );
                }
            }
            Event::Alias(_) => {
                self.fail("YAML_ALIAS_FORBIDDEN", "YAML aliases are forbidden");
            }
            Event::Scalar(raw, style, anchor_id, tag) => {
                if !self.bump_node() {
                    return;
                }
                if anchor_id != 0 {
                    self.fail("YAML_ANCHOR_FORBIDDEN", "YAML anchors are forbidden");
                    return;
                }
                if let Some(t) = tag {
                    self.fail("YAML_TAG_FORBIDDEN", format!("YAML tags are forbidden: {t}"));
                    return;
                }
                if self.waiting_for_map_key() {
                    let key = raw.into_owned();
                    if key == "<<" {
                        self.fail(
                            "YAML_MERGE_KEY_FORBIDDEN",
                            "YAML merge key '<<' is forbidden",
                        );
                        return;
                    }
                    if let Some(Frame::Map { map, pending_key }) = self.stack.last_mut() {
                        if map.contains_key(&key) {
                            self.fail(
                                "DUPLICATE_YAML_KEY",
                                format!("duplicate YAML mapping key: '{key}'"),
                            );
                            return;
                        }
                        *pending_key = Some(key);
                    }
                } else {
                    match self.parse_scalar(&raw, style) {
                        Ok(val) => self.push_value(val),
                        Err(e) => self.error = Some(e),
                    }
                }
            }
            Event::SequenceStart(anchor_id, tag) => {
                if !self.bump_node() {
                    return;
                }
                if anchor_id != 0 {
                    self.fail("YAML_ANCHOR_FORBIDDEN", "YAML anchors are forbidden");
                    return;
                }
                if let Some(t) = tag {
                    self.fail("YAML_TAG_FORBIDDEN", format!("YAML tags are forbidden: {t}"));
                    return;
                }
                if self.waiting_for_map_key() {
                    self.fail(
                        "INVALID_YAML_KEY",
                        "sequence cannot be used as a YAML mapping key",
                    );
                    return;
                }
                if self.stack.len() >= MAX_DEPTH {
                    self.fail(
                        "YAML_LIMIT_EXCEEDED",
                        format!("YAML nesting depth exceeds limit of {MAX_DEPTH}"),
                    );
                    return;
                }
                self.stack.push(Frame::Seq(Vec::new()));
            }
            Event::SequenceEnd => match self.stack.pop() {
                Some(Frame::Seq(items)) => self.push_value(Value::Array(items)),
                _ => self.fail("YAML_PARSE_ERROR", "unexpected sequence end"),
            },
            Event::MappingStart(anchor_id, tag) => {
                if !self.bump_node() {
                    return;
                }
                if anchor_id != 0 {
                    self.fail("YAML_ANCHOR_FORBIDDEN", "YAML anchors are forbidden");
                    return;
                }
                if let Some(t) = tag {
                    self.fail("YAML_TAG_FORBIDDEN", format!("YAML tags are forbidden: {t}"));
                    return;
                }
                if self.waiting_for_map_key() {
                    self.fail(
                        "INVALID_YAML_KEY",
                        "mapping cannot be used as a YAML mapping key",
                    );
                    return;
                }
                if self.stack.len() >= MAX_DEPTH {
                    self.fail(
                        "YAML_LIMIT_EXCEEDED",
                        format!("YAML nesting depth exceeds limit of {MAX_DEPTH}"),
                    );
                    return;
                }
                self.stack.push(Frame::Map {
                    map: Map::new(),
                    pending_key: None,
                });
            }
            Event::MappingEnd => match self.stack.pop() {
                Some(Frame::Map {
                    map,
                    pending_key: None,
                }) => self.push_value(Value::Object(map)),
                _ => self.fail("YAML_PARSE_ERROR", "unexpected mapping end"),
            },
        }
    }
}

/// Parses strict YAML 1.2 into a `serde_json::Value`, rejecting tags, anchors, aliases,
/// merge keys, duplicate keys, non-finite numbers, and excessive size/depth/nodes.
pub fn parse_yaml_value(input: &str) -> KovResult<Value> {
    if input.len() > MAX_YAML_BYTES {
        return Err(KovError::contract_invalid(
            "YAML_LIMIT_EXCEEDED",
            format!("YAML input exceeds {MAX_YAML_BYTES} bytes"),
        ));
    }
    let mut parser = Parser::new_from_str(input);
    let mut builder = StrictYamlBuilder::new();
    parser
        .load(&mut builder, false)
        .map_err(|e| KovError::contract_invalid("YAML_SYNTAX_ERROR", e.to_string()))?;

    if let Some(err) = builder.error {
        return Err(err);
    }
    builder.root.ok_or_else(|| {
        KovError::contract_invalid("EMPTY_YAML", "YAML document is empty")
    })
}

/// Parses strict YAML 1.2 directly into a strongly typed Rust struct.
pub fn parse_yaml_strict<T: DeserializeOwned>(input: &str) -> KovResult<T> {
    let value = parse_yaml_value(input)?;
    serde_json::from_value(value).map_err(|e| {
        KovError::contract_invalid("CONTRACT_SCHEMA_ERROR", format!("schema validation failed: {e}"))
    })
}

/// Parses strict JSON into `T`, rejecting duplicate object keys, excessive depth, and size > 2 MiB.
pub fn parse_json_strict<T: DeserializeOwned>(input: &str) -> KovResult<T> {
    if input.len() > MAX_YAML_BYTES {
        return Err(KovError::contract_invalid(
            "JSON_LIMIT_EXCEEDED",
            format!("JSON input exceeds {MAX_YAML_BYTES} bytes"),
        ));
    }
    validate_json_no_duplicate_keys(input)?;
    serde_json::from_str(input).map_err(|e| {
        KovError::contract_invalid("JSON_SCHEMA_ERROR", format!("JSON schema error: {e}"))
    })
}

pub fn validate_json_no_duplicate_keys(input: &str) -> KovResult<()> {
    let bytes = input.as_bytes();
    let mut idx = 0usize;
    skip_ws(bytes, &mut idx);
    check_json_value(bytes, &mut idx, 0)?;
    skip_ws(bytes, &mut idx);
    if idx != bytes.len() {
        return Err(KovError::contract_invalid(
            "JSON_SYNTAX_ERROR",
            "trailing characters after JSON value",
        ));
    }
    Ok(())
}

fn skip_ws(b: &[u8], idx: &mut usize) {
    while *idx < b.len() && matches!(b[*idx], b' ' | b'\t' | b'\r' | b'\n') {
        *idx += 1;
    }
}

fn parse_json_string(b: &[u8], idx: &mut usize) -> KovResult<String> {
    if *idx >= b.len() || b[*idx] != b'"' {
        return Err(KovError::contract_invalid(
            "JSON_SYNTAX_ERROR",
            "expected JSON string",
        ));
    }
    let start = *idx;
    *idx += 1;
    while *idx < b.len() {
        match b[*idx] {
            b'"' => {
                *idx += 1;
                let slice = std::str::from_utf8(&b[start..*idx]).map_err(|e| {
                    KovError::contract_invalid("JSON_SYNTAX_ERROR", e.to_string())
                })?;
                return serde_json::from_str::<String>(slice).map_err(|e| {
                    KovError::contract_invalid("JSON_SYNTAX_ERROR", e.to_string())
                });
            }
            b'\\' => {
                *idx += 2;
            }
            _ => {
                *idx += 1;
            }
        }
    }
    Err(KovError::contract_invalid(
        "JSON_SYNTAX_ERROR",
        "unterminated JSON string",
    ))
}

fn check_json_value(b: &[u8], idx: &mut usize, depth: usize) -> KovResult<()> {
    if depth > MAX_DEPTH {
        return Err(KovError::contract_invalid(
            "JSON_LIMIT_EXCEEDED",
            format!("JSON nesting depth exceeds {MAX_DEPTH}"),
        ));
    }
    skip_ws(b, idx);
    if *idx >= b.len() {
        return Err(KovError::contract_invalid(
            "JSON_SYNTAX_ERROR",
            "unexpected end of JSON",
        ));
    }
    match b[*idx] {
        b'{' => {
            *idx += 1;
            skip_ws(b, idx);
            let mut keys = std::collections::HashSet::new();
            if *idx < b.len() && b[*idx] == b'}' {
                *idx += 1;
                return Ok(());
            }
            loop {
                skip_ws(b, idx);
                let key = parse_json_string(b, idx)?;
                if !keys.insert(key.clone()) {
                    return Err(KovError::contract_invalid(
                        "DUPLICATE_JSON_KEY",
                        format!("duplicate JSON key: '{key}'"),
                    ));
                }
                skip_ws(b, idx);
                if *idx >= b.len() || b[*idx] != b':' {
                    return Err(KovError::contract_invalid(
                        "JSON_SYNTAX_ERROR",
                        "expected ':' after object key",
                    ));
                }
                *idx += 1;
                check_json_value(b, idx, depth + 1)?;
                skip_ws(b, idx);
                if *idx >= b.len() {
                    return Err(KovError::contract_invalid(
                        "JSON_SYNTAX_ERROR",
                        "unterminated JSON object",
                    ));
                }
                if b[*idx] == b',' {
                    *idx += 1;
                } else if b[*idx] == b'}' {
                    *idx += 1;
                    return Ok(());
                } else {
                    return Err(KovError::contract_invalid(
                        "JSON_SYNTAX_ERROR",
                        "expected ',' or '}' in JSON object",
                    ));
                }
            }
        }
        b'[' => {
            *idx += 1;
            skip_ws(b, idx);
            if *idx < b.len() && b[*idx] == b']' {
                *idx += 1;
                return Ok(());
            }
            loop {
                check_json_value(b, idx, depth + 1)?;
                skip_ws(b, idx);
                if *idx >= b.len() {
                    return Err(KovError::contract_invalid(
                        "JSON_SYNTAX_ERROR",
                        "unterminated JSON array",
                    ));
                }
                if b[*idx] == b',' {
                    *idx += 1;
                } else if b[*idx] == b']' {
                    *idx += 1;
                    return Ok(());
                } else {
                    return Err(KovError::contract_invalid(
                        "JSON_SYNTAX_ERROR",
                        "expected ',' or ']' in JSON array",
                    ));
                }
            }
        }
        b'"' => {
            let _ = parse_json_string(b, idx)?;
            Ok(())
        }
        _ => {
            while *idx < b.len() && !matches!(b[*idx], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n') {
                *idx += 1;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_duplicate_yaml_keys() {
        let yaml = "a: 1\na: 2\n";
        let err = parse_yaml_value(yaml).unwrap_err();
        assert_eq!(err.reason_code(), "DUPLICATE_YAML_KEY");
    }

    #[test]
    fn rejects_anchors_aliases_tags_merge_and_nan() {
        assert_eq!(
            parse_yaml_value("a: &x 1\nb: *x\n").unwrap_err().reason_code(),
            "YAML_ANCHOR_FORBIDDEN"
        );
        assert_eq!(
            parse_yaml_value("a: !!str hello\n").unwrap_err().reason_code(),
            "YAML_TAG_FORBIDDEN"
        );
        assert_eq!(
            parse_yaml_value("sub:\n  <<: {x: 1}\n").unwrap_err().reason_code(),
            "YAML_MERGE_KEY_FORBIDDEN"
        );
        assert_eq!(
            parse_yaml_value("x: .nan\n").unwrap_err().reason_code(),
            "NON_FINITE_NUMBER"
        );
    }

    #[test]
    fn rejects_duplicate_json_keys() {
        let json = r#"{"a": 1, "a": 2}"#;
        let err = validate_json_no_duplicate_keys(json).unwrap_err();
        assert_eq!(err.reason_code(), "DUPLICATE_JSON_KEY");
    }
}
