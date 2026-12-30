//! Lightweight stdio JSON-RPC 2.0 client for SQL Language Servers (`sqls`, `sql-language-server`).
#![allow(dead_code)]

use std::{
    collections::{HashMap, HashSet},
    process::Stdio,
    sync::Arc,
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::{Mutex, mpsc},
};

use crate::{
    app::{DiagSeverity, Diagnostic},
    kernel::Event,
    magic::SqlDialect,
};

/// Encode a JSON-RPC 2.0 message with `Content-Length` framing.
pub fn encode_rpc(msg: &Value) -> Vec<u8> {
    let body = serde_json::to_vec(msg).unwrap_or_default();
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let mut out = Vec::with_capacity(header.len() + body.len());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(&body);
    out
}

/// Extract one complete `Content-Length` JSON-RPC frame from `buf`, if available.
pub fn decode_rpc_frame(buf: &mut Vec<u8>) -> Option<Value> {
    let header_end = buf.windows(4).position(|w| w == b"\r\n\r\n")?;
    let header = std::str::from_utf8(&buf[..header_end]).ok()?;
    let len: usize = header
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case("content-length").then(|| v.trim().parse().ok())?
        })?;
    let total = header_end + 4 + len;
    if buf.len() < total {
        return None;
    }
    let body = buf[header_end + 4..total].to_vec();
    buf.drain(..total);
    serde_json::from_slice(&body).ok()
}

/// Resolve which SQL LSP binary to spawn based on `[sql].lsp` and `PATH`.
pub fn resolve_lsp_command(setting: &str) -> Option<(&'static str, &'static [&'static str])> {
    let on_path = |bin: &str| {
        std::env::var_os("PATH").is_some_and(|paths| {
            std::env::split_paths(&paths).any(|dir| dir.join(bin).is_file())
        })
    };
    match setting.trim().to_ascii_lowercase().as_str() {
        "off" | "none" => None,
        "sqls" => on_path("sqls").then_some(("sqls", &[])),
        "sql-language-server" => {
            on_path("sql-language-server").then_some(("sql-language-server", &["up", "--method", "stdio"]))
        }
        _ => {
            if on_path("sqls") {
                Some(("sqls", &[]))
            } else if on_path("sql-language-server") {
                Some(("sql-language-server", &["up", "--method", "stdio"]))
            } else {
                None
            }
        }
    }
}

pub struct SqlLsp {
    stdin_tx: mpsc::UnboundedSender<Vec<u8>>,
    next_id: i64,
    docs: HashMap<String, i32>,
    pending_completions: Arc<Mutex<HashMap<i64, String>>>,
    _child_guard: tokio::task::JoinHandle<()>,
}

impl SqlLsp {
    pub fn spawn(setting: &str, events_tx: mpsc::UnboundedSender<Event>) -> Option<Self> {
        let (bin, args) = resolve_lsp_command(setting)?;
        let mut child = Command::new(bin)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .ok()?;

        let mut stdin = child.stdin.take()?;
        let mut stdout = child.stdout.take()?;
        let (stdin_tx, mut stdin_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let pending_completions: Arc<Mutex<HashMap<i64, String>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let pending_read = Arc::clone(&pending_completions);

        tokio::spawn(async move {
            while let Some(bytes) = stdin_rx.recv().await {
                if stdin.write_all(&bytes).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
            }
        });

        let handle = tokio::spawn(async move {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                match stdout.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                }
                while let Some(msg) = decode_rpc_frame(&mut buf) {
                    if let Some(id) = msg.get("id").and_then(Value::as_i64)
                        && let Some(uri) = pending_read.lock().await.remove(&id)
                        && let Some(result) = msg.get("result")
                    {
                        let items = extract_completion_items(result);
                        if !items.is_empty() {
                            let _ = events_tx.send(Event::SqlLspCompletions { uri, items });
                        }
                    } else if msg.get("method").and_then(Value::as_str)
                        == Some("textDocument/publishDiagnostics")
                        && let Some(params) = msg.get("params")
                        && let Some(uri) = params.get("uri").and_then(Value::as_str)
                    {
                        let diags = extract_diagnostics(params);
                        let _ = events_tx.send(Event::SqlLspDiagnostics {
                            uri: uri.to_string(),
                            items: diags,
                        });
                    }
                }
            }
            let _ = child.kill().await;
        });

        let mut client = Self {
            stdin_tx,
            next_id: 1,
            docs: HashMap::new(),
            pending_completions,
            _child_guard: handle,
        };
        client.send_request(
            "initialize",
            json!({
                "processId": std::process::id(),
                "rootUri": Value::Null,
                "capabilities": {}
            }),
        );
        client.send_notification("initialized", json!({}));
        Some(client)
    }

    fn send_notification(&self, method: &str, params: Value) {
        let msg = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        let _ = self.stdin_tx.send(encode_rpc(&msg));
    }

    fn send_request(&mut self, method: &str, params: Value) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let _ = self.stdin_tx.send(encode_rpc(&msg));
        id
    }

    pub fn configure_dialect(&self, dialect: SqlDialect, dsn: &str) {
        let driver = match dialect {
            SqlDialect::Sqlite => "sqlite3",
            SqlDialect::Postgres => "postgresql",
            SqlDialect::Mysql => "mysql",
            _ => return,
        };
        self.send_notification(
            "workspace/didChangeConfiguration",
            json!({
                "settings": {
                    "sqls": {
                        "connections": [{ "driver": driver, "dataSourceName": dsn }]
                    }
                }
            }),
        );
    }

    pub fn sync_doc(&mut self, uri: &str, text: &str) {
        if let Some(ver) = self.docs.get_mut(uri) {
            *ver += 1;
            let v = *ver;
            self.send_notification(
                "textDocument/didChange",
                json!({
                    "textDocument": { "uri": uri, "version": v },
                    "contentChanges": [{ "text": text }]
                }),
            );
        } else {
            self.docs.insert(uri.to_string(), 1);
            self.send_notification(
                "textDocument/didOpen",
                json!({
                    "textDocument": {
                        "uri": uri,
                        "languageId": "sql",
                        "version": 1,
                        "text": text
                    }
                }),
            );
        }
    }

    pub fn request_completion(&mut self, uri: &str, line: usize, character: usize) {
        let id = self.send_request(
            "textDocument/completion",
            json!({
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character }
            }),
        );
        if let Ok(mut guard) = self.pending_completions.try_lock() {
            guard.insert(id, uri.to_string());
        }
    }
}

fn extract_completion_items(result: &Value) -> Vec<(String, String)> {
    let arr = result
        .as_array()
        .or_else(|| result.get("items").and_then(Value::as_array));
    let Some(items) = arr else { return Vec::new() };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for it in items {
        let label = it.get("label").and_then(Value::as_str).unwrap_or("");
        if !label.is_empty() && seen.insert(label.to_string()) {
            let detail = it.get("detail").and_then(Value::as_str).unwrap_or("sql-lsp");
            out.push((label.to_string(), detail.to_string()));
        }
    }
    out
}

fn extract_diagnostics(params: &Value) -> Vec<Diagnostic> {
    let Some(arr) = params.get("diagnostics").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|d| {
            let line = d.pointer("/range/start/line")?.as_u64()? as usize;
            let message = d.get("message")?.as_str()?.trim().to_string();
            let sev = match d.get("severity").and_then(Value::as_u64) {
                Some(1) | None => DiagSeverity::Error,
                _ => DiagSeverity::Warning,
            };
            Some(Diagnostic { line: line + 1, severity: sev, message })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_and_decode_rpc_frames() {
        let m1 = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize"});
        let m2 = json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": "u", "diagnostics": [{"range": {"start": {"line": 2}}, "severity": 1, "message": "bad sql"}]}});
        let mut wire = encode_rpc(&m1);
        wire.extend_from_slice(&encode_rpc(&m2));

        let split = wire.len() - 5;
        let mut partial = wire[..split].to_vec();
        assert_eq!(decode_rpc_frame(&mut partial), Some(m1));
        assert!(decode_rpc_frame(&mut partial).is_none());
        partial.extend_from_slice(&wire[split..]);
        let decoded2 = decode_rpc_frame(&mut partial).unwrap();
        assert_eq!(decoded2["method"], "textDocument/publishDiagnostics");
        let diags = extract_diagnostics(&decoded2["params"]);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].line, 3);
        assert_eq!(diags[0].message, "bad sql");
    }
}
