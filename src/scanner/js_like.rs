use crate::model::Symbol;
use crate::scanner::dedupe_symbols;
use crate::scanner::tree_sitter_units::{TreeSitterDefinition, scan_tree_sitter};

pub struct JavaScriptLikeScanner;

impl crate::scanner::LanguageScanner for JavaScriptLikeScanner {
    fn extensions(&self) -> &'static [&'static str] {
        &["js", "jsx", "ts", "tsx"]
    }

    fn scan(&self, project: &str, rel_path: &str, text: &str) -> Result<Vec<Symbol>, String> {
        let definition = TreeSitterDefinition {
            language: language_for_path(rel_path),
            unit_query: query_for_path(rel_path),
            kind_from_node: js_kind_from_node,
            allow_bang_calls: false,
        };
        scan_tree_sitter(&definition, project, rel_path, text).map(dedupe_symbols)
    }
}

fn query_for_path(rel_path: &str) -> &'static str {
    if rel_path.ends_with(".ts") || rel_path.ends_with(".tsx") {
        TS_TSX_REVIEW_UNITS_QUERY
    } else {
        JS_JSX_REVIEW_UNITS_QUERY
    }
}

fn language_for_path(rel_path: &str) -> tree_sitter::Language {
    if rel_path.ends_with(".ts") {
        tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()
    } else if rel_path.ends_with(".tsx") {
        tree_sitter_typescript::LANGUAGE_TSX.into()
    } else {
        tree_sitter_javascript::LANGUAGE.into()
    }
}

fn js_kind_from_node(node_kind: &str) -> &'static str {
    match node_kind {
        "class_declaration" | "abstract_class_declaration" => "class",
        "method_definition" => "method",
        "function_declaration" | "generator_function_declaration" | "variable_declarator" => {
            "function"
        }
        _ => "symbol",
    }
}

const JS_JSX_REVIEW_UNITS_QUERY: &str = r#"
(class_declaration name: (identifier) @name) @unit
(function_declaration name: (identifier) @name) @unit
(generator_function_declaration name: (identifier) @name) @unit
(method_definition name: [
  (property_identifier)
  (private_property_identifier)
  (identifier)
] @name) @unit
(variable_declarator
  name: (identifier) @name
  value: [
    (arrow_function)
    (function_expression)
  ]) @unit
"#;

const TS_TSX_REVIEW_UNITS_QUERY: &str = r#"
(class_declaration name: (type_identifier) @name) @unit
(abstract_class_declaration name: (type_identifier) @name) @unit
(function_declaration name: (identifier) @name) @unit
(generator_function_declaration name: (identifier) @name) @unit
(method_definition name: [
  (property_identifier)
  (private_property_identifier)
] @name) @unit
(variable_declarator
  name: (identifier) @name
  value: [
    (arrow_function)
    (function_expression)
  ]) @unit
"#;
