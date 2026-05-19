use crate::model::Symbol;
use crate::scanner::dedupe_symbols;
use crate::scanner::tree_sitter_units::{TreeSitterDefinition, scan_tree_sitter};

pub struct RubyScanner;

impl crate::scanner::LanguageScanner for RubyScanner {
    fn extensions(&self) -> &'static [&'static str] {
        &["rb"]
    }

    fn scan(&self, project: &str, rel_path: &str, text: &str) -> Result<Vec<Symbol>, String> {
        let definition = TreeSitterDefinition {
            language: tree_sitter_ruby::LANGUAGE.into(),
            unit_query: RUBY_REVIEW_UNITS_QUERY,
            kind_from_node: ruby_kind_from_node,
            allow_bang_calls: true,
        };
        scan_tree_sitter(&definition, project, rel_path, text).map(dedupe_symbols)
    }
}

fn ruby_kind_from_node(node_kind: &str) -> &'static str {
    match node_kind {
        "class" => "class",
        "module" => "module",
        "method" | "singleton_method" => "method",
        _ => "symbol",
    }
}

const RUBY_REVIEW_UNITS_QUERY: &str = r#"
(class name: (_) @name) @unit
(module name: (_) @name) @unit
(method name: (_) @name) @unit
(singleton_method name: (_) @name) @unit
"#;
