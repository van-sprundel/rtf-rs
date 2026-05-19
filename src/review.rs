use crate::model::{ReviewItem, Status, Symbol};
use crate::storage::{delete_review, load_dependencies, load_reviews, load_symbols, save_review};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

pub fn mark_reviewed(db: &Path, root: &Path, symbol: &Symbol) -> Result<(), String> {
    let symbols = load_symbols(db, root)?;
    let reviews = load_reviews(db, root)?;
    let dependencies_by_key = load_dependencies(db, root)?;
    let current_hashes = symbols
        .iter()
        .map(|symbol| (symbol.key(), symbol.body_hash.clone()))
        .collect::<HashMap<_, _>>();
    let dependencies = direct_dependencies(symbol, &symbols);
    let unreviewed_dependencies = dependencies
        .iter()
        .filter_map(|dependency| {
            let (status, _) =
                review_status(dependency, &reviews, &dependencies_by_key, &current_hashes);
            (status != Status::Reviewed).then(|| {
                format!(
                    "{}:{} {} is {}",
                    dependency.path,
                    dependency.start_line,
                    dependency.display_name(),
                    status.as_str()
                )
            })
        })
        .collect::<Vec<_>>();
    if !unreviewed_dependencies.is_empty() {
        return Err(format!(
            "cannot mark {} reviewed until direct dependencies are reviewed: {}",
            symbol.display_name(),
            unreviewed_dependencies.join(", ")
        ));
    }
    save_review(db, root, symbol, &dependencies)
}

pub fn mark_unreviewed(db: &Path, root: &Path, symbol: &Symbol) -> Result<(), String> {
    delete_review(db, root, &symbol.key())
}

pub fn all_review_items(db: &Path, root: &Path) -> Result<Vec<ReviewItem>, String> {
    let symbols = load_symbols(db, root)?;
    let reviews = load_reviews(db, root)?;
    let dependencies = load_dependencies(db, root)?;
    let by_key = symbols
        .iter()
        .map(|symbol| (symbol.key(), symbol.body_hash.clone()))
        .collect::<HashMap<_, _>>();
    Ok(symbols
        .into_iter()
        .map(|symbol| {
            let (status, reason) = review_status(&symbol, &reviews, &dependencies, &by_key);
            ReviewItem {
                symbol,
                status,
                reason,
            }
        })
        .collect())
}

pub fn print_status(db: &Path, root: &Path, limit: usize, show_all: bool) -> Result<(), String> {
    let (items, counts) = status_data(db, root)?;
    println!("workspace {}", root.display());
    println!(
        "symbols {} | reviewed {} | unreviewed {} | changed {} | dependency_changed {}",
        items.len(),
        counts.get("reviewed").copied().unwrap_or(0),
        counts.get("unreviewed").copied().unwrap_or(0),
        counts.get("changed").copied().unwrap_or(0),
        counts.get("dependency_changed").copied().unwrap_or(0),
    );
    for item in visible_items(items, limit, show_all) {
        println!("{}", format_review_item(&item));
    }
    Ok(())
}

pub fn status_json(db: &Path, root: &Path, limit: usize, show_all: bool) -> Result<Value, String> {
    let (items, counts) = status_data(db, root)?;
    Ok(json!({
        "workspace": root,
        "counts": counts,
        "items": visible_items(items, limit, show_all)
            .iter()
            .map(review_item_json)
            .collect::<Vec<_>>(),
    }))
}

fn status_data(
    db: &Path,
    root: &Path,
) -> Result<(Vec<ReviewItem>, HashMap<&'static str, usize>), String> {
    let mut items = all_review_items(db, root)?;
    let mut counts: HashMap<&'static str, usize> = HashMap::new();
    for item in &items {
        *counts.entry(item.status.as_str()).or_default() += 1;
    }
    items.sort_by(review_sort);
    Ok((items, counts))
}

fn visible_items(mut items: Vec<ReviewItem>, limit: usize, show_all: bool) -> Vec<ReviewItem> {
    items.retain(|item| show_all || item.status != Status::Reviewed);
    items.sort_by(review_sort);
    items.into_iter().take(limit).collect()
}

pub fn next_review_item(db: &Path, root: &Path) -> Result<Option<ReviewItem>, String> {
    let mut items = all_review_items(db, root)?
        .into_iter()
        .filter(|item| item.status != Status::Reviewed)
        .collect::<Vec<_>>();
    items.sort_by(review_sort);
    Ok(items.into_iter().next())
}

pub fn print_explanation(db: &Path, root: &Path, symbol: &Symbol) -> Result<(), String> {
    let item = item_for_symbol(db, root, symbol)?;
    println!("{}", format_review_item(&item));
    if item.status != Status::DependencyChanged {
        return Ok(());
    }
    let symbols_by_key = load_symbols(db, root)?
        .into_iter()
        .map(|symbol| (symbol.key(), symbol))
        .collect::<HashMap<_, _>>();
    for (dependency_key, _) in load_dependencies(db, root)?
        .remove(&symbol.key())
        .unwrap_or_default()
    {
        if let Some(dependency) = symbols_by_key.get(&dependency_key) {
            println!(
                "dependency changed {}:{} {}",
                dependency.path, dependency.start_line, dependency.name
            );
        } else {
            println!("dependency removed");
        }
    }
    Ok(())
}

pub fn explanation_json(db: &Path, root: &Path, symbol: &Symbol) -> Result<Value, String> {
    let item = item_for_symbol(db, root, symbol)?;
    if item.status != Status::DependencyChanged {
        return Ok(json!({
            "item": review_item_json(&item),
            "dependencies": [],
        }));
    }
    let symbols_by_key = load_symbols(db, root)?
        .into_iter()
        .map(|symbol| (symbol.key(), symbol))
        .collect::<HashMap<_, _>>();
    let dependencies = load_dependencies(db, root)?
        .remove(&symbol.key())
        .unwrap_or_default()
        .into_iter()
        .filter_map(
            |(dependency_key, reviewed_hash)| match symbols_by_key.get(&dependency_key) {
                Some(dependency) if dependency.body_hash != reviewed_hash => Some(json!({
                    "key": dependency_key,
                    "reviewedHash": reviewed_hash,
                    "currentHash": dependency.body_hash,
                    "symbol": symbol_json(dependency),
                })),
                None => Some(json!({
                    "key": dependency_key,
                    "reviewedHash": reviewed_hash,
                    "removed": true,
                })),
                _ => None,
            },
        )
        .collect::<Vec<_>>();
    Ok(json!({
        "item": review_item_json(&item),
        "dependencies": dependencies,
    }))
}

pub fn review_item_json(item: &ReviewItem) -> Value {
    json!({
        "status": item.status.as_str(),
        "reason": item.reason,
        "symbol": symbol_json(&item.symbol),
    })
}

pub fn symbol_json(symbol: &Symbol) -> Value {
    json!({
        "key": symbol.key(),
        "project": symbol.project,
        "path": symbol.path,
        "name": symbol.name,
        "displayName": symbol.display_name(),
        "kind": symbol.kind,
        "scope": symbol.scope,
        "startLine": symbol.start_line,
        "endLine": symbol.end_line,
        "bodyHash": symbol.body_hash,
        "calls": symbol.calls,
    })
}

fn item_for_symbol(db: &Path, root: &Path, symbol: &Symbol) -> Result<ReviewItem, String> {
    Ok(all_review_items(db, root)?
        .into_iter()
        .find(|item| item.symbol.key() == symbol.key())
        .unwrap_or_else(|| ReviewItem {
            symbol: symbol.clone(),
            status: Status::Unreviewed,
            reason: "never marked reviewed",
        }))
}

fn direct_dependencies<'a>(symbol: &Symbol, symbols: &'a [Symbol]) -> Vec<&'a Symbol> {
    let calls: BTreeSet<&str> = symbol.calls.iter().map(String::as_str).collect();
    symbols
        .iter()
        .filter(|candidate| {
            candidate.key() != symbol.key() && calls.contains(candidate.name.as_str())
        })
        .collect()
}

fn review_status(
    symbol: &Symbol,
    reviews: &HashMap<String, String>,
    dependencies: &HashMap<String, Vec<(String, String)>>,
    current_hashes: &HashMap<String, String>,
) -> (Status, &'static str) {
    let key = symbol.key();
    let Some(reviewed_hash) = reviews.get(&key) else {
        return (Status::Unreviewed, "never marked reviewed");
    };
    if reviewed_hash != &symbol.body_hash {
        return (Status::Changed, "symbol body changed since review");
    }
    for (dependency_key, dependency_hash) in dependencies.get(&key).into_iter().flatten() {
        if current_hashes.get(dependency_key) != Some(dependency_hash) {
            return (
                Status::DependencyChanged,
                "direct dependency changed since review",
            );
        }
    }
    (Status::Reviewed, "review hash still matches")
}

fn review_sort(a: &ReviewItem, b: &ReviewItem) -> std::cmp::Ordering {
    (
        status_priority(a.status),
        kind_priority(&a.symbol.kind),
        a.symbol.path.as_str(),
        a.symbol.start_line,
    )
        .cmp(&(
            status_priority(b.status),
            kind_priority(&b.symbol.kind),
            b.symbol.path.as_str(),
            b.symbol.start_line,
        ))
}

fn status_priority(status: Status) -> usize {
    match status {
        Status::Changed => 0,
        Status::DependencyChanged => 1,
        Status::Unreviewed => 2,
        Status::Reviewed => 3,
    }
}

fn kind_priority(kind: &str) -> usize {
    match kind {
        "function" | "method" | "def" => 0,
        "class" => 1,
        "module" => 2,
        _ => 5,
    }
}

fn format_review_item(item: &ReviewItem) -> String {
    format!(
        "{:<18} {}:{} {} ({})",
        item.status.as_str(),
        item.symbol.path,
        item.symbol.start_line,
        item.symbol.display_name(),
        item.reason
    )
}
