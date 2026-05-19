use crate::model::Symbol;
use crate::scanner::{extract_calls, extract_named_declarations};
use crate::util::hash_body;
use std::collections::BTreeSet;
use tree_sitter::{Language, Node, Parser, Query, QueryCursor, StreamingIterator};

pub struct TreeSitterDefinition {
    pub language: Language,
    pub unit_query: &'static str,
    pub kind_from_node: fn(&str) -> &'static str,
}

pub fn scan_tree_sitter(
    definition: &TreeSitterDefinition,
    project: &str,
    rel_path: &str,
    text: &str,
) -> Result<Vec<Symbol>, String> {
    let mut parser = Parser::new();
    parser
        .set_language(&definition.language)
        .map_err(|error| format!("failed to load parser: {error}"))?;
    let tree = parser
        .parse(text, None)
        .ok_or_else(|| "tree-sitter failed to parse file".to_string())?;
    let query = Query::new(&definition.language, definition.unit_query)
        .map_err(|error| format!("invalid tree-sitter query: {error}"))?;
    let capture_names = query.capture_names();
    let unit_capture = capture_names
        .iter()
        .position(|name| *name == "unit")
        .ok_or_else(|| "tree-sitter query must capture @unit".to_string())?;
    let name_capture = capture_names
        .iter()
        .position(|name| *name == "name")
        .ok_or_else(|| "tree-sitter query must capture @name".to_string())?;

    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&query, tree.root_node(), text.as_bytes());
    let mut symbols = Vec::new();
    while let Some(query_match) = matches.next() {
        let mut unit_node = None;
        let mut name_node = None;
        for capture in query_match.captures {
            if capture.index as usize == unit_capture {
                unit_node = Some(capture.node);
            } else if capture.index as usize == name_capture {
                name_node = Some(capture.node);
            }
        }
        let (Some(unit), Some(name)) = (unit_node, name_node) else {
            continue;
        };
        if has_function_ancestor(unit, definition) {
            continue;
        }
        let snippet = &text[unit.byte_range()];
        let local_names = extract_named_declarations(snippet);
        let unit_name = text[name.byte_range()].to_string();
        let mut symbol = Symbol {
            project: project.to_string(),
            path: rel_path.to_string(),
            name: unit_name.clone(),
            kind: (definition.kind_from_node)(unit.kind()).to_string(),
            scope: String::new(),
            start_line: unit.start_position().row + 1,
            end_line: unit.end_position().row + 1,
            body_hash: hash_body(snippet),
            calls: external_calls(snippet, &unit_name, &local_names),
        };
        symbol.scope = scope_for(unit, text, definition);
        symbols.push(symbol);
    }
    Ok(symbols)
}

fn external_calls(snippet: &str, unit_name: &str, local_names: &BTreeSet<String>) -> Vec<String> {
    extract_calls(snippet)
        .into_iter()
        .filter(|call| call != unit_name && !local_names.contains(call))
        .collect()
}

fn has_function_ancestor(unit: Node, definition: &TreeSitterDefinition) -> bool {
    let mut parent = unit.parent();
    while let Some(node) = parent {
        let kind = (definition.kind_from_node)(node.kind());
        if matches!(kind, "method" | "function") {
            return true;
        }
        parent = node.parent();
    }
    false
}

fn scope_for(unit: Node, text: &str, definition: &TreeSitterDefinition) -> String {
    let mut names = Vec::new();
    let mut parent = unit.parent();
    while let Some(node) = parent {
        let kind = (definition.kind_from_node)(node.kind());
        if matches!(kind, "class" | "module" | "method" | "function")
            && let Some(name) = child_name(node, text)
        {
            names.push(name);
        }
        parent = node.parent();
    }
    names.reverse();
    names.join(".")
}

fn child_name(node: Node, text: &str) -> Option<String> {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if matches!(child.kind(), "identifier" | "constant" | "scope_resolution") {
            return Some(text[child.byte_range()].to_string());
        }
    }
    None
}
