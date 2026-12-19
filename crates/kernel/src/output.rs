//! Cell outputs: iopub messages in, nbformat output objects out. The
//! collector applies `clear_output` and `update_display_data`, joins
//! consecutive stream text, and caps what one cell can hold so that a
//! runaway loop cannot fill memory or the notebook file.

use serde_json::{Map, Value, json};

#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    Stream {
        name: String,
        text: String,
    },
    Display {
        data: Map<String, Value>,
        metadata: Map<String, Value>,
        display_id: Option<String>,
    },
    Result {
        execution_count: Option<i64>,
        data: Map<String, Value>,
        metadata: Map<String, Value>,
    },
    Error {
        ename: String,
        evalue: String,
        traceback: Vec<String>,
    },
    Clear {
        wait: bool,
    },
    UpdateDisplay {
        data: Map<String, Value>,
        metadata: Map<String, Value>,
        display_id: String,
    },
}

fn obj(v: Option<&Value>) -> Map<String, Value> {
    v.and_then(Value::as_object).cloned().unwrap_or_default()
}

fn text(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or("").to_string()
}

fn display_id(content: &Value) -> Option<String> {
    content
        .get("transient")
        .and_then(|t| t.get("display_id"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

impl Output {
    /// The output carried by an iopub message, if it is one.
    pub fn from_message(msg_type: &str, c: &Value) -> Option<Output> {
        Some(match msg_type {
            "stream" => Output::Stream {
                name: text(c.get("name")),
                text: text(c.get("text")),
            },
            "display_data" => Output::Display {
                data: obj(c.get("data")),
                metadata: obj(c.get("metadata")),
                display_id: display_id(c),
            },
            "execute_result" => Output::Result {
                execution_count: c.get("execution_count").and_then(Value::as_i64),
                data: obj(c.get("data")),
                metadata: obj(c.get("metadata")),
            },
            "error" => Output::Error {
                ename: text(c.get("ename")),
                evalue: text(c.get("evalue")),
                traceback: c
                    .get("traceback")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(|l| text(Some(l))).collect())
                    .unwrap_or_default(),
            },
            "clear_output" => Output::Clear {
                wait: c.get("wait").and_then(Value::as_bool).unwrap_or(false),
            },
            "update_display_data" => Output::UpdateDisplay {
                data: obj(c.get("data")),
                metadata: obj(c.get("metadata")),
                display_id: display_id(c)?,
            },
            _ => return None,
        })
    }
}

/// Per-cell limits.
pub const MAX_STREAM_CHARS: usize = 1_000_000;
pub const MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Default)]
pub struct OutputCollector {
    outputs: Vec<Value>,
    /// The display id of each output, where it has one.
    ids: Vec<Option<String>>,
    clear_pending: bool,
    bytes: usize,
    dropped: usize,
}

fn size_of(v: &Value) -> usize {
    serde_json::to_string(v).map(|s| s.len()).unwrap_or(0)
}

/// Keep the end of an over-long stream: when it passes the limit, it is
/// cut to three quarters of it, so the next appends are cheap again.
fn cap_stream(s: &mut String) {
    if s.len() <= MAX_STREAM_CHARS {
        return;
    }
    let chars = s.chars().count();
    if chars > MAX_STREAM_CHARS {
        let skip = chars - MAX_STREAM_CHARS * 3 / 4;
        let tail: String = s.chars().skip(skip).collect();
        *s = format!(
            "[earlier output not kept: this cell printed more than {MAX_STREAM_CHARS} characters]\n{tail}"
        );
    }
}

impl OutputCollector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn outputs(&self) -> &[Value] {
        &self.outputs
    }

    pub fn into_outputs(mut self) -> Vec<Value> {
        self.note_dropped();
        self.outputs
    }

    fn note_dropped(&mut self) {
        if self.dropped > 0 {
            self.outputs.push(json!({
                "output_type": "stream",
                "name": "stderr",
                "text": format!(
                    "[{} more outputs not kept: this cell's output passed {} MB]\n",
                    self.dropped,
                    MAX_OUTPUT_BYTES / 1024 / 1024
                ),
            }));
            self.ids.push(None);
            self.dropped = 0;
        }
    }

    fn clear(&mut self) {
        self.outputs.clear();
        self.ids.clear();
        self.bytes = 0;
        self.dropped = 0;
    }

    fn push(&mut self, v: Value, id: Option<String>) {
        let n = size_of(&v);
        if self.bytes + n > MAX_OUTPUT_BYTES {
            self.dropped += 1;
            return;
        }
        self.bytes += n;
        self.outputs.push(v);
        self.ids.push(id);
    }

    /// Apply one output. Returns whether the visible outputs changed.
    pub fn apply(&mut self, o: Output) -> bool {
        if let Output::Clear { wait } = o {
            if wait {
                self.clear_pending = true;
                return false;
            }
            self.clear();
            return true;
        }
        if self.clear_pending && !matches!(o, Output::UpdateDisplay { .. }) {
            self.clear_pending = false;
            self.clear();
        }
        match o {
            Output::Stream { name, text } => {
                if let Some(last) = self.outputs.last_mut() {
                    let same = last.get("output_type").and_then(Value::as_str) == Some("stream")
                        && last.get("name").and_then(Value::as_str) == Some(name.as_str());
                    if same {
                        let mut joined = last
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let before = joined.len();
                        joined.push_str(&text);
                        cap_stream(&mut joined);
                        self.bytes = self.bytes + joined.len() - before.min(joined.len());
                        last["text"] = Value::String(joined);
                        return true;
                    }
                }
                let mut text = text;
                cap_stream(&mut text);
                self.push(
                    json!({"output_type": "stream", "name": name, "text": text}),
                    None,
                );
            }
            Output::Display {
                data,
                metadata,
                display_id,
            } => self.push(
                json!({"output_type": "display_data", "data": data, "metadata": metadata}),
                display_id,
            ),
            Output::Result {
                execution_count,
                data,
                metadata,
            } => self.push(
                json!({
                    "output_type": "execute_result",
                    "execution_count": execution_count,
                    "data": data,
                    "metadata": metadata,
                }),
                None,
            ),
            Output::Error {
                ename,
                evalue,
                traceback,
            } => self.push(
                json!({
                    "output_type": "error",
                    "ename": ename,
                    "evalue": evalue,
                    "traceback": traceback,
                }),
                None,
            ),
            Output::UpdateDisplay {
                data,
                metadata,
                display_id,
            } => {
                let mut changed = false;
                for (i, id) in self.ids.iter().enumerate() {
                    if id.as_deref() == Some(display_id.as_str()) {
                        self.outputs[i]["data"] = Value::Object(data.clone());
                        self.outputs[i]["metadata"] = Value::Object(metadata.clone());
                        changed = true;
                    }
                }
                return changed;
            }
            Output::Clear { .. } => {}
        }
        true
    }
}

/// The text of an error output, with ANSI colour codes removed.
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for d in chars.by_ref() {
                if d.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(name: &str, t: &str) -> Output {
        Output::Stream {
            name: name.into(),
            text: t.into(),
        }
    }

    #[test]
    fn streams_join_and_clear_applies() {
        let mut c = OutputCollector::new();
        c.apply(stream("stdout", "a\n"));
        c.apply(stream("stdout", "b\n"));
        c.apply(stream("stderr", "x\n"));
        assert_eq!(c.outputs().len(), 2);
        assert_eq!(c.outputs()[0]["text"], "a\nb\n");

        // clear_output(wait=True) clears when the next output arrives.
        assert!(!c.apply(Output::Clear { wait: true }));
        assert_eq!(c.outputs().len(), 2);
        c.apply(stream("stdout", "c\n"));
        assert_eq!(c.outputs().len(), 1);
        assert!(c.apply(Output::Clear { wait: false }));
        assert!(c.outputs().is_empty());
    }

    #[test]
    fn displays_update_by_id() {
        let mut c = OutputCollector::new();
        let mut d = Map::new();
        d.insert("text/plain".into(), json!("0%"));
        c.apply(Output::Display {
            data: d.clone(),
            metadata: Map::new(),
            display_id: Some("p".into()),
        });
        d.insert("text/plain".into(), json!("100%"));
        assert!(c.apply(Output::UpdateDisplay {
            data: d,
            metadata: Map::new(),
            display_id: "p".into(),
        }));
        assert_eq!(c.outputs()[0]["data"]["text/plain"], "100%");
        assert!(!c.apply(Output::UpdateDisplay {
            data: Map::new(),
            metadata: Map::new(),
            display_id: "other".into(),
        }));
    }

    #[test]
    fn output_is_capped() {
        let mut c = OutputCollector::new();
        let line = "x".repeat(1000) + "\n";
        for _ in 0..2000 {
            c.apply(stream("stdout", &line));
        }
        let t = c.outputs()[0]["text"].as_str().expect("text");
        assert!(t.starts_with('['), "a note says what was not kept");
        assert!(t.chars().count() < MAX_STREAM_CHARS + 100);

        let mut c = OutputCollector::new();
        let big = "y".repeat(3 * 1024 * 1024);
        for _ in 0..5 {
            let mut d = Map::new();
            d.insert("text/plain".into(), json!(big));
            c.apply(Output::Display {
                data: d,
                metadata: Map::new(),
                display_id: None,
            });
        }
        let outs = c.into_outputs();
        assert_eq!(outs.len(), 3, "two kept, then a note");
        assert!(
            outs[2]["text"]
                .as_str()
                .expect("note")
                .contains("3 more outputs")
        );
    }

    #[test]
    fn ansi_codes_are_removed() {
        assert_eq!(
            strip_ansi("\u{1b}[0;31mValueError\u{1b}[0m: bad"),
            "ValueError: bad"
        );
    }
}
