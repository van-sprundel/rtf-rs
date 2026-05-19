use crate::model::{ReviewItem, Status, Symbol};
use crate::review::{all_review_items, mark_reviewed, mark_unreviewed};
use crate::scanner::{scan_workspace, symbol_at};
use crate::storage::{ensure_workspace, migrate, replace_symbols};
use crate::util::default_db_path;
use crate::workspace::posix_path;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

pub fn run(root: Option<PathBuf>, db: Option<PathBuf>) -> Result<(), String> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    Server {
        reader: BufReader::new(stdin.lock()),
        writer: stdout.lock(),
        root,
        db,
        open_documents: HashMap::new(),
        shutdown_requested: false,
    }
    .run()
}

struct Server<R, W> {
    reader: BufReader<R>,
    writer: W,
    root: Option<PathBuf>,
    db: Option<PathBuf>,
    open_documents: HashMap<String, PathBuf>,
    shutdown_requested: bool,
}

impl<R: Read, W: Write> Server<R, W> {
    fn run(&mut self) -> Result<(), String> {
        while let Some(message) = self.read_message()? {
            let value: Value =
                serde_json::from_str(&message).map_err(|error| format!("invalid json: {error}"))?;
            if let Some(method) = value
                .get("method")
                .and_then(Value::as_str)
                .map(ToString::to_string)
            {
                if value.get("id").is_some() {
                    self.handle_request(value, &method)?;
                } else {
                    self.handle_notification(value, &method)?;
                }
            }
        }
        Ok(())
    }

    fn handle_request(&mut self, value: Value, method: &str) -> Result<(), String> {
        match method {
            "initialize" => {
                self.capture_initialize_root(&value)?;
                self.respond(
                    value["id"].clone(),
                    json!({
                        "capabilities": {
                            "textDocumentSync": {
                                "openClose": true,
                                "change": 0,
                                "save": { "includeText": false }
                            },
                            "codeActionProvider": {
                                "codeActionKinds": ["quickfix"]
                            },
                            "executeCommandProvider": {
                                "commands": [
                                    "rtf.markReviewed",
                                    "rtf.markUnreviewed"
                                ]
                            }
                        },
                        "serverInfo": {
                            "name": "review-through-files",
                            "version": env!("CARGO_PKG_VERSION")
                        }
                    }),
                )
            }
            "shutdown" => {
                self.shutdown_requested = true;
                self.respond(value["id"].clone(), Value::Null)
            }
            "textDocument/codeAction" => {
                let id = value["id"].clone();
                let actions = self.code_actions(&value)?;
                self.respond(id, actions)
            }
            "workspace/executeCommand" => self.execute_command(value),
            _ => self.respond_error(value["id"].clone(), -32601, "method not found"),
        }
    }

    fn handle_notification(&mut self, value: Value, method: &str) -> Result<(), String> {
        match method {
            "initialized" => Ok(()),
            "exit" => {
                if self.shutdown_requested {
                    Ok(())
                } else {
                    Err("LSP client exited before shutdown".to_string())
                }
            }
            "textDocument/didOpen" => {
                if let Some(uri) = text_document_uri(&value) {
                    let _ = self.track_document(uri);
                    self.try_publish_for_uri(uri)?;
                }
                Ok(())
            }
            "textDocument/didChange" | "textDocument/didSave" => {
                if let Some(uri) = text_document_uri(&value) {
                    self.try_publish_for_uri(uri)?;
                }
                Ok(())
            }
            "textDocument/didClose" => {
                if let Some(uri) = text_document_uri(&value) {
                    self.open_documents.remove(uri);
                    self.publish_diagnostics(uri, Vec::new())?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn capture_initialize_root(&mut self, value: &Value) -> Result<(), String> {
        if self.root.is_some() {
            return Ok(());
        }
        let params = &value["params"];
        if let Some(uri) = params.get("rootUri").and_then(Value::as_str) {
            self.root = Some(uri_to_path(uri)?);
        } else if let Some(path) = params.get("rootPath").and_then(Value::as_str) {
            self.root = Some(canonicalize(Path::new(path))?);
        } else if let Some(folder) = params
            .get("workspaceFolders")
            .and_then(Value::as_array)
            .and_then(|folders| folders.first())
            .and_then(|folder| folder.get("uri"))
            .and_then(Value::as_str)
        {
            self.root = Some(uri_to_path(folder)?);
        }
        Ok(())
    }

    fn track_document(&mut self, uri: &str) -> Result<(), String> {
        self.open_documents
            .insert(uri.to_string(), uri_to_path(uri)?);
        Ok(())
    }

    fn try_publish_for_uri(&mut self, uri: &str) -> Result<(), String> {
        if let Err(error) = self.publish_for_uri(uri) {
            self.publish_diagnostics(uri, vec![error_diagnostic(error)])?;
        }
        Ok(())
    }

    fn publish_for_uri(&mut self, uri: &str) -> Result<(), String> {
        let path = uri_to_path(uri)?;
        if let Some(root) = self.root_for_file(&path)? {
            let db = self.refresh_workspace(&root)?;
            let rel_path = posix_path(path.strip_prefix(&root).unwrap_or(&path));
            let diagnostics = all_review_items(&db, &root)?
                .into_iter()
                .filter(|item| item.symbol.path == rel_path)
                .filter(|item| item.status != Status::Reviewed)
                .map(diagnostic_for_item)
                .collect::<Vec<_>>();
            self.publish_diagnostics(uri, diagnostics)?;
        }
        Ok(())
    }

    fn refresh_workspace(&self, root: &Path) -> Result<PathBuf, String> {
        let db = self.db.clone().unwrap_or_else(|| default_db_path(root));
        migrate(&db)?;
        ensure_workspace(&db, root)?;
        let symbols = scan_workspace(root)?;
        replace_symbols(&db, root, &symbols)?;
        Ok(db)
    }

    fn code_actions(&mut self, value: &Value) -> Result<Value, String> {
        let Some(uri) = text_document_uri(value) else {
            return Ok(json!([]));
        };
        let Some(line) = request_start_line(value) else {
            return Ok(json!([]));
        };
        let Some(item) = self.review_item_at_uri_line(uri, line + 1)? else {
            return Ok(json!([]));
        };

        let mut actions = Vec::new();
        if item.status == Status::Blocked {
            return Ok(Value::Array(actions));
        }
        let (title, command, preferred) = if item.status == Status::Reviewed {
            (
                format!("Mark unreviewed: {}", item.symbol.display_name()),
                "rtf.markUnreviewed",
                true,
            )
        } else {
            (
                format!("Mark reviewed: {}", item.symbol.display_name()),
                "rtf.markReviewed",
                true,
            )
        };
        actions.push(json!({
            "title": title,
            "kind": "quickfix",
            "isPreferred": preferred,
            "command": {
                "title": title,
                "command": command,
                "arguments": [{
                    "uri": uri,
                    "line": line
                }]
            }
        }));
        Ok(Value::Array(actions))
    }

    fn execute_command(&mut self, value: Value) -> Result<(), String> {
        let id = value["id"].clone();
        let command = value["params"]["command"].as_str();
        match command {
            Some("rtf.markReviewed") => match self.mark_reviewed_command(&value) {
                Ok(result) => self.respond(id, result),
                Err(error) => self.respond_error(id, -32000, &error),
            },
            Some("rtf.markUnreviewed") => match self.mark_unreviewed_command(&value) {
                Ok(result) => self.respond(id, result),
                Err(error) => self.respond_error(id, -32000, &error),
            },
            Some(_) | None => self.respond_error(id, -32601, "method not found"),
        }
    }

    fn mark_reviewed_command(&mut self, value: &Value) -> Result<Value, String> {
        let (root, db, symbol) = self.command_target(value, "rtf.markReviewed")?;
        mark_reviewed(&db, &root, &symbol)?;
        self.refresh_open_documents()?;

        Ok(json!({
            "marked": {
                "name": symbol.display_name(),
                "path": symbol.path,
                "line": symbol.start_line
            }
        }))
    }

    fn mark_unreviewed_command(&mut self, value: &Value) -> Result<Value, String> {
        let (root, db, symbol) = self.command_target(value, "rtf.markUnreviewed")?;
        mark_unreviewed(&db, &root, &symbol)?;
        self.refresh_open_documents()?;

        Ok(json!({
            "unmarked": {
                "name": symbol.display_name(),
                "path": symbol.path,
                "line": symbol.start_line
            }
        }))
    }

    fn command_target(
        &mut self,
        value: &Value,
        command_name: &str,
    ) -> Result<(PathBuf, PathBuf, Symbol), String> {
        let args = value["params"]["arguments"]
            .as_array()
            .ok_or_else(|| format!("{command_name} requires arguments"))?;
        let arg = args
            .first()
            .ok_or_else(|| format!("{command_name} requires a target"))?;
        let uri = arg["uri"]
            .as_str()
            .ok_or_else(|| format!("{command_name} target requires a uri"))?;
        let line = arg["line"]
            .as_u64()
            .ok_or_else(|| format!("{command_name} target requires a line"))?
            as usize;

        let path = uri_to_path(uri)?;
        let root = self
            .root_for_file(&path)?
            .ok_or_else(|| format!("cannot find workspace root for {}", path.display()))?;
        let db = self.refresh_workspace(&root)?;
        let symbol = symbol_at(&root, &path, line + 1)?
            .ok_or_else(|| format!("no symbol found at {}:{}", path.display(), line + 1))?;
        Ok((root, db, symbol))
    }

    fn review_item_at_uri_line(
        &mut self,
        uri: &str,
        one_based_line: usize,
    ) -> Result<Option<ReviewItem>, String> {
        let path = uri_to_path(uri)?;
        let Some(root) = self.root_for_file(&path)? else {
            return Ok(None);
        };
        let db = self.refresh_workspace(&root)?;
        let Some(symbol) = symbol_at(&root, &path, one_based_line)? else {
            return Ok(None);
        };
        Ok(all_review_items(&db, &root)?
            .into_iter()
            .find(|item| item.symbol.key() == symbol.key()))
    }

    fn refresh_open_documents(&mut self) -> Result<(), String> {
        let uris = self.open_documents.keys().cloned().collect::<Vec<_>>();
        for uri in uris {
            self.try_publish_for_uri(&uri)?;
        }
        Ok(())
    }

    fn root_for_file(&self, path: &Path) -> Result<Option<PathBuf>, String> {
        if let Some(root) = &self.root {
            return Ok(Some(root.clone()));
        }
        let Some(parent) = path.parent() else {
            return Ok(None);
        };
        canonicalize(parent).map(Some)
    }

    fn publish_diagnostics(&mut self, uri: &str, diagnostics: Vec<Value>) -> Result<(), String> {
        self.notify(
            "textDocument/publishDiagnostics",
            json!({
                "uri": uri,
                "diagnostics": diagnostics
            }),
        )
    }

    fn read_message(&mut self) -> Result<Option<String>, String> {
        let mut content_length = None;
        loop {
            let mut line = String::new();
            let bytes = self
                .reader
                .read_line(&mut line)
                .map_err(|error| format!("cannot read LSP header: {error}"))?;
            if bytes == 0 {
                return Ok(None);
            }
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                break;
            }
            if let Some(value) = line.strip_prefix("Content-Length:") {
                content_length = Some(
                    value
                        .trim()
                        .parse::<usize>()
                        .map_err(|_| format!("invalid Content-Length header: {line}"))?,
                );
            }
        }
        let length = content_length.ok_or_else(|| "missing Content-Length header".to_string())?;
        let mut body = vec![0; length];
        self.reader
            .read_exact(&mut body)
            .map_err(|error| format!("cannot read LSP body: {error}"))?;
        String::from_utf8(body)
            .map(Some)
            .map_err(|error| format!("invalid utf-8 LSP body: {error}"))
    }

    fn respond(&mut self, id: Value, result: Value) -> Result<(), String> {
        self.write(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result
        }))
    }

    fn respond_error(&mut self, id: Value, code: i64, message: &str) -> Result<(), String> {
        self.write(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": code,
                "message": message
            }
        }))
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        self.write(json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params
        }))
    }

    fn write(&mut self, value: Value) -> Result<(), String> {
        let body = serde_json::to_string(&value).map_err(|error| error.to_string())?;
        write!(
            self.writer,
            "Content-Length: {}\r\n\r\n{}",
            body.len(),
            body
        )
        .map_err(|error| format!("cannot write LSP message: {error}"))?;
        self.writer
            .flush()
            .map_err(|error| format!("cannot flush LSP message: {error}"))
    }
}

fn text_document_uri(value: &Value) -> Option<&str> {
    value
        .get("params")?
        .get("textDocument")?
        .get("uri")?
        .as_str()
}

fn request_start_line(value: &Value) -> Option<usize> {
    value
        .get("params")?
        .get("range")?
        .get("start")?
        .get("line")?
        .as_u64()
        .map(|line| line as usize)
}

fn error_diagnostic(message: String) -> Value {
    json!({
        "range": {
            "start": { "line": 0, "character": 0 },
            "end": { "line": 0, "character": 0 }
        },
        "severity": 2,
        "source": "rtf",
        "message": format!("review-through-files failed: {message}")
    })
}

fn diagnostic_for_item(item: ReviewItem) -> Value {
    let start_line = item.symbol.start_line.saturating_sub(1);
    json!({
        "range": {
            "start": { "line": start_line, "character": 0 },
            "end": { "line": start_line, "character": 1 }
        },
        "severity": severity_for_status(item.status),
        "code": item.status.as_str(),
        "source": "rtf",
        "message": format!(
            "{}: {} ({})",
            item.status.as_str(),
            item.symbol.display_name(),
            item.reason
        )
    })
}

fn severity_for_status(status: Status) -> u8 {
    match status {
        Status::Reviewed => 4,
        Status::Unreviewed => 3,
        Status::Changed | Status::DependencyChanged | Status::Blocked => 2,
    }
}

fn uri_to_path(uri: &str) -> Result<PathBuf, String> {
    const PREFIX: &str = "file://";
    let Some(rest) = uri.strip_prefix(PREFIX) else {
        return Err(format!("unsupported uri: {uri}"));
    };
    let path = if rest.starts_with('/') {
        percent_decode(rest)
    } else {
        let (_, path) = rest
            .split_once('/')
            .ok_or_else(|| format!("unsupported file uri: {uri}"))?;
        format!("/{}", percent_decode(path))
    };
    canonicalize(Path::new(&path))
}

fn canonicalize(path: &Path) -> Result<PathBuf, String> {
    fs::canonicalize(path).map_err(|error| format!("cannot resolve {}: {error}", path.display()))
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if let Some(byte) = percent_encoded_byte(bytes, i) {
            decoded.push(byte);
            i += 3;
            continue;
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&decoded).to_string()
}

fn percent_encoded_byte(bytes: &[u8], index: usize) -> Option<u8> {
    if bytes.get(index) != Some(&b'%') {
        return None;
    }
    let hex = std::str::from_utf8(bytes.get(index + 1..index + 3)?).ok()?;
    u8::from_str_radix(hex, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_file_uri_paths() {
        assert_eq!(
            percent_decode("/tmp/project%20space/source.rb"),
            "/tmp/project space/source.rb"
        );
    }
}
