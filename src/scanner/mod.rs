mod js_like;
mod ruby;
mod tree_sitter_units;

use crate::model::Symbol;
use crate::workspace::{
    detect_projects, is_skippable_io_error, nearest_project, posix_path, source_files,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

pub trait LanguageScanner {
    fn extensions(&self) -> &'static [&'static str];
    fn scan(&self, project: &str, rel_path: &str, text: &str) -> Result<Vec<Symbol>, String>;
}

pub fn language_scanners() -> Vec<Box<dyn LanguageScanner>> {
    vec![
        Box::new(ruby::RubyScanner),
        Box::new(js_like::JavaScriptLikeScanner),
    ]
}

pub fn supported_extensions() -> Vec<&'static str> {
    let mut extensions = BTreeSet::new();
    for scanner in language_scanners() {
        for extension in scanner.extensions() {
            extensions.insert(*extension);
        }
    }
    extensions.into_iter().collect()
}

pub fn scan_workspace(root: &Path) -> Result<Vec<Symbol>, String> {
    let projects = detect_projects(root)?;
    let extensions = supported_extensions();
    let scanners = language_scanners();
    let mut symbols = Vec::new();
    for file in source_files(root, &extensions)? {
        let project = nearest_project(root, &file, &projects);
        symbols.extend(scan_file_with(&scanners, root, &project, &file)?);
    }
    symbols.sort_by(|a, b| {
        (a.path.as_str(), a.start_line, a.name.as_str()).cmp(&(
            b.path.as_str(),
            b.start_line,
            b.name.as_str(),
        ))
    });
    Ok(symbols)
}

pub fn symbol_at(root: &Path, target_path: &Path, line: usize) -> Result<Option<Symbol>, String> {
    let project = nearest_project(root, target_path, &detect_projects(root)?);
    let scanners = language_scanners();
    let mut containing = scan_file_with(&scanners, root, &project, target_path)?
        .into_iter()
        .filter(|symbol| symbol.start_line <= line && line <= symbol.end_line)
        .collect::<Vec<_>>();
    containing.sort_by_key(|symbol| {
        (
            symbol.end_line - symbol.start_line,
            std::cmp::Reverse(symbol.start_line),
        )
    });
    Ok(containing.into_iter().next())
}

fn scan_file_with(
    scanners: &[Box<dyn LanguageScanner>],
    root: &Path,
    project: &str,
    file: &Path,
) -> Result<Vec<Symbol>, String> {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if is_skippable_io_error(&error) => return Ok(Vec::new()),
        Err(error) => return Err(format!("cannot read {}: {error}", file.display())),
    };
    let rel_path = posix_path(file.strip_prefix(root).unwrap_or(file));
    let Some(extension) = file.extension().and_then(|extension| extension.to_str()) else {
        return Ok(Vec::new());
    };
    for scanner in scanners {
        if scanner.extensions().contains(&extension) {
            return scanner.scan(project, &rel_path, &text);
        }
    }
    Ok(Vec::new())
}

pub fn dedupe_symbols(symbols: Vec<Symbol>) -> Vec<Symbol> {
    let mut by_identity: BTreeMap<(String, String, usize, String), Symbol> = BTreeMap::new();
    for symbol in symbols {
        let identity = (
            symbol.path.clone(),
            symbol.name.clone(),
            symbol.start_line,
            symbol.kind.clone(),
        );
        let replace = by_identity
            .get(&identity)
            .map(|previous| symbol.end_line > previous.end_line)
            .unwrap_or(true);
        if replace {
            by_identity.insert(identity, symbol);
        }
    }
    by_identity.into_values().collect()
}

pub fn extract_calls(text: &str, allow_bang_calls: bool) -> Vec<String> {
    let ignored: BTreeSet<&str> = [
        "async",
        "case",
        "catch",
        "class",
        "constructor",
        "def",
        "do",
        "else",
        "elsif",
        "for",
        "function",
        "if",
        "module",
        "new",
        "return",
        "super",
        "switch",
        "unless",
        "while",
    ]
    .into_iter()
    .collect();
    let mut calls = BTreeSet::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if is_identifier_start(chars[i]) {
            let start = i;
            i += 1;
            while i < chars.len() && is_identifier_continue(chars[i]) {
                i += 1;
            }
            let mut name: String = chars[start..i].iter().collect();
            let mut j = i;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            let is_call_delimiter =
                j < chars.len() && (chars[j] == '(' || (allow_bang_calls && chars[j] == '!'));
            if j < chars.len()
                && is_call_delimiter
                && !ignored.contains(name.as_str())
                && !is_ambient_call(&name)
                && !has_receiver(&chars, start)
            {
                if allow_bang_calls && chars[j] == '!' {
                    name.push('!');
                }
                calls.insert(name);
            }
        } else {
            i += 1;
        }
    }
    calls.into_iter().collect()
}

fn has_receiver(chars: &[char], identifier_start: usize) -> bool {
    let Some(previous_index) = previous_non_whitespace(chars, identifier_start) else {
        return false;
    };
    match chars[previous_index] {
        '.' => true,
        ':' => previous_non_whitespace(chars, previous_index)
            .map(|index| chars[index] == ':')
            .unwrap_or(false),
        '>' => previous_non_whitespace(chars, previous_index)
            .map(|index| chars[index] == '-')
            .unwrap_or(false),
        _ => false,
    }
}

fn previous_non_whitespace(chars: &[char], before: usize) -> Option<usize> {
    let mut index = before;
    while index > 0 {
        index -= 1;
        if !chars[index].is_whitespace() {
            return Some(index);
        }
    }
    None
}

fn is_ambient_call(name: &str) -> bool {
    matches!(
        name,
        "AbortController"
            | "Boolean"
            | "CustomEvent"
            | "Date"
            | "Error"
            | "Event"
            | "EventSource"
            | "FormData"
            | "Map"
            | "Math"
            | "Number"
            | "Promise"
            | "RegExp"
            | "ResizeObserver"
            | "Set"
            | "String"
            | "URL"
            | "URLSearchParams"
            | "addEventListener"
            | "removeEventListener"
            | "setTimeout"
            | "clearTimeout"
            | "setInterval"
            | "clearInterval"
            | "fetch"
            | "false"
            | "isFinite"
            | "isNaN"
            | "null"
            | "parseFloat"
            | "parseInt"
            | "requestAnimationFrame"
            | "true"
            | "undefined"
    ) || is_react_hook_name(name)
}

fn is_react_hook_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("use") else {
        return false;
    };
    !rest.is_empty() && rest.chars().next().is_some_and(char::is_uppercase)
}

pub fn extract_named_declarations(text: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let tokens = tokens(text);
    for window in tokens.windows(2) {
        if matches!(window[0].as_str(), "function" | "const" | "let" | "var") {
            names.insert(window[1].clone());
        }
    }
    names
}

fn tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if is_identifier_start(chars[i]) {
            let start = i;
            i += 1;
            while i < chars.len() && is_identifier_continue(chars[i]) {
                i += 1;
            }
            tokens.push(chars[start..i].iter().collect());
        } else {
            i += 1;
        }
    }
    tokens
}

fn is_identifier_start(char: char) -> bool {
    char.is_ascii_alphabetic() || char == '_'
}

fn is_identifier_continue(char: char) -> bool {
    char.is_ascii_alphanumeric() || char == '_' || char == '$'
}

#[cfg(test)]
mod tests {
    use super::extract_calls;

    #[test]
    fn extract_calls_ignores_receiver_methods() {
        let calls = extract_calls(
            r#"
            apiFetch('/users');
            response.json();
            items.map(item => transform(item));
            maybe?.close();
            Service::run();
            $this->save();
            // do not treat comment text like code!
            const emptyRow = () => ({id: createRowId(), userId: null});
            "#,
            false,
        );

        assert_eq!(calls, vec!["apiFetch", "createRowId", "transform"]);
    }
}
