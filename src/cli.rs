use crate::lsp;
use crate::review::{
    explanation_json, mark_reviewed, mark_unreviewed, next_review_item, print_explanation,
    print_status, review_item_json, status_json, symbol_json,
};
use crate::scanner::{scan_workspace, symbol_at};
use crate::storage::{ensure_workspace, migrate, replace_symbols};
use crate::util::default_db_path;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug)]
struct Args {
    db: Option<PathBuf>,
    command: String,
    command_args: Vec<String>,
}

pub fn run(argv: Vec<String>) -> Result<(), String> {
    let args = parse_args(argv)?;
    match args.command.as_str() {
        "lsp" => {
            let root = args
                .command_args
                .first()
                .map(PathBuf::from)
                .map(normalize_root)
                .transpose()?;
            lsp::run(root, args.db)?;
        }
        "init" => {
            let root = arg_root(&args.command_args, 0)?;
            let db = args.db.unwrap_or_else(|| default_db_path(&root));
            migrate(&db)?;
            ensure_workspace(&db, &root)?;
            println!("initialized {}", root.display());
            println!("database {}", db.display());
        }
        "scan" => {
            let root = arg_root(&args.command_args, 0)?;
            let db = args.db.unwrap_or_else(|| default_db_path(&root));
            migrate(&db)?;
            ensure_workspace(&db, &root)?;
            let symbols = scan_workspace(&root)?;
            replace_symbols(&db, &root, &symbols)?;
            println!("scanned {} symbols in {}", symbols.len(), root.display());
        }
        "status" => {
            let (root, limit, show_all, json_output) = parse_status_args(&args.command_args)?;
            let db = args.db.unwrap_or_else(|| default_db_path(&root));
            migrate(&db)?;
            ensure_workspace(&db, &root)?;
            let symbols = scan_workspace(&root)?;
            replace_symbols(&db, &root, &symbols)?;
            if json_output {
                print_json(status_json(&db, &root, limit, show_all)?)?;
            } else {
                print_status(&db, &root, limit, show_all)?;
            }
        }
        "next" => {
            let (root, json_output) = parse_root_json_args(&args.command_args, 0)?;
            let db = args.db.unwrap_or_else(|| default_db_path(&root));
            migrate(&db)?;
            ensure_workspace(&db, &root)?;
            let symbols = scan_workspace(&root)?;
            replace_symbols(&db, &root, &symbols)?;
            let item = next_review_item(&db, &root)?;
            if json_output {
                print_json(json!({
                    "workspace": root,
                    "item": item.as_ref().map(review_item_json),
                }))?;
            } else {
                match item {
                    Some(item) => println!(
                        "{:<18} {}:{} {} ({})",
                        item.status.as_str(),
                        item.symbol.path,
                        item.symbol.start_line,
                        item.symbol.display_name(),
                        item.reason
                    ),
                    None => println!("no unreviewed or stale symbols"),
                }
            }
        }
        "mark" => {
            let (target, root, json_output) =
                parse_target_root_json_args(&args.command_args, "mark")?;
            let db = args.db.unwrap_or_else(|| default_db_path(&root));
            migrate(&db)?;
            ensure_workspace(&db, &root)?;
            let (target_path, line) = parse_target(&target, &root)?;
            let symbols = scan_workspace(&root)?;
            replace_symbols(&db, &root, &symbols)?;
            let symbol = symbol_at(&root, &target_path, line)?
                .ok_or_else(|| format!("no symbol found at {}:{line}", target_path.display()))?;
            mark_reviewed(&db, &root, &symbol)?;
            if json_output {
                print_json(json!({
                    "workspace": root,
                    "reviewed": symbol_json(&symbol),
                }))?;
            } else {
                println!(
                    "reviewed {}:{} {}",
                    symbol.path,
                    symbol.start_line,
                    symbol.display_name()
                );
            }
        }
        "unmark" => {
            let (target, root, json_output) =
                parse_target_root_json_args(&args.command_args, "unmark")?;
            let db = args.db.unwrap_or_else(|| default_db_path(&root));
            migrate(&db)?;
            ensure_workspace(&db, &root)?;
            let (target_path, line) = parse_target(&target, &root)?;
            let symbols = scan_workspace(&root)?;
            replace_symbols(&db, &root, &symbols)?;
            let symbol = symbol_at(&root, &target_path, line)?
                .ok_or_else(|| format!("no symbol found at {}:{line}", target_path.display()))?;
            mark_unreviewed(&db, &root, &symbol)?;
            if json_output {
                print_json(json!({
                    "workspace": root,
                    "unreviewed": symbol_json(&symbol),
                }))?;
            } else {
                println!(
                    "unreviewed {}:{} {}",
                    symbol.path,
                    symbol.start_line,
                    symbol.display_name()
                );
            }
        }
        "why-stale" => {
            let (target, root, json_output) =
                parse_target_root_json_args(&args.command_args, "why-stale")?;
            let db = args.db.unwrap_or_else(|| default_db_path(&root));
            migrate(&db)?;
            ensure_workspace(&db, &root)?;
            let (target_path, line) = parse_target(&target, &root)?;
            let symbols = scan_workspace(&root)?;
            replace_symbols(&db, &root, &symbols)?;
            let symbol = symbol_at(&root, &target_path, line)?
                .ok_or_else(|| format!("no symbol found at {}:{line}", target_path.display()))?;
            if json_output {
                print_json(explanation_json(&db, &root, &symbol)?)?;
            } else {
                print_explanation(&db, &root, &symbol)?;
            }
        }
        _ => return Err(format!("unknown command: {}", args.command)),
    }

    Ok(())
}

fn parse_args(argv: Vec<String>) -> Result<Args, String> {
    let mut db = None;
    let mut rest = Vec::new();
    let mut iter = argv.into_iter();
    while let Some(arg) = iter.next() {
        if arg == "--db" {
            let value = iter
                .next()
                .ok_or_else(|| "--db requires a path".to_string())?;
            db = Some(PathBuf::from(value));
        } else {
            rest.push(arg);
            rest.extend(iter);
            break;
        }
    }
    if rest.is_empty() {
        return Err(help());
    }
    Ok(Args {
        db,
        command: rest[0].clone(),
        command_args: rest[1..].to_vec(),
    })
}

fn help() -> String {
    "usage: rtf [--db PATH] <init|scan|status|next|mark|unmark|why-stale|lsp> [args] [--json]"
        .to_string()
}

fn parse_status_args(args: &[String]) -> Result<(PathBuf, usize, bool, bool), String> {
    let mut root = None;
    let mut limit = 20usize;
    let mut show_all = false;
    let mut json_output = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--limit" => {
                i += 1;
                limit = args
                    .get(i)
                    .ok_or_else(|| "--limit requires a number".to_string())?
                    .parse()
                    .map_err(|_| "--limit must be a number".to_string())?;
            }
            "--all" => show_all = true,
            "--json" => json_output = true,
            value => root = Some(PathBuf::from(value)),
        }
        i += 1;
    }
    Ok((
        normalize_root(root.unwrap_or_else(|| PathBuf::from(".")))?,
        limit,
        show_all,
        json_output,
    ))
}

fn arg_root(args: &[String], index: usize) -> Result<PathBuf, String> {
    normalize_root(
        args.get(index)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(".")),
    )
}

fn parse_root_json_args(args: &[String], root_index: usize) -> Result<(PathBuf, bool), String> {
    let mut json_output = false;
    let mut positional = Vec::new();
    for arg in args {
        if arg == "--json" {
            json_output = true;
        } else {
            positional.push(arg.clone());
        }
    }
    Ok((arg_root(&positional, root_index)?, json_output))
}

fn parse_target_root_json_args(
    args: &[String],
    command: &str,
) -> Result<(String, PathBuf, bool), String> {
    let mut json_output = false;
    let mut positional = Vec::new();
    for arg in args {
        if arg == "--json" {
            json_output = true;
        } else {
            positional.push(arg.clone());
        }
    }
    let target = positional
        .first()
        .cloned()
        .ok_or_else(|| format!("{command} requires path:line"))?;
    Ok((target, arg_root(&positional, 1)?, json_output))
}

fn print_json(value: serde_json::Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(&value).map_err(|error| error.to_string())?;
    println!("{text}");
    Ok(())
}

fn normalize_root(path: PathBuf) -> Result<PathBuf, String> {
    fs::canonicalize(&path).map_err(|error| format!("cannot resolve {}: {error}", path.display()))
}

fn parse_target(target: &str, root: &Path) -> Result<(PathBuf, usize), String> {
    let (path, line) = target
        .rsplit_once(':')
        .ok_or_else(|| "target must look like path/to/file:line".to_string())?;
    let line = line
        .parse()
        .map_err(|_| "target line must be a number".to_string())?;
    let path = PathBuf::from(path);
    let absolute = if path.is_absolute() {
        path
    } else {
        root.join(path)
    };
    Ok((
        fs::canonicalize(&absolute)
            .map_err(|error| format!("cannot resolve {}: {error}", absolute.display()))?,
        line,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Status;
    use crate::review::all_review_items;
    use std::env;
    use std::fs;

    #[test]
    fn ruby_symbol_changes_after_review() {
        let root = temp_root("ruby");
        let source = root.join("app/service.rb");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(
            &source,
            "class Service\n  def call\n    helper\n  end\n\n  def helper\n    1\n  end\nend\n",
        )
        .unwrap();
        let db = root.join("state.sqlite3");

        run(vec![
            "--db".into(),
            db.display().to_string(),
            "scan".into(),
            root.display().to_string(),
        ])
        .unwrap();
        run(vec![
            "--db".into(),
            db.display().to_string(),
            "mark".into(),
            "app/service.rb:6".into(),
            root.display().to_string(),
        ])
        .unwrap();
        run(vec![
            "--db".into(),
            db.display().to_string(),
            "mark".into(),
            "app/service.rb:2".into(),
            root.display().to_string(),
        ])
        .unwrap();
        assert_eq!(count_status(&db, &root, Status::Reviewed), 2);

        fs::write(
            &source,
            "class Service\n  def call\n    helper + 1\n  end\n\n  def helper\n    1\n  end\nend\n",
        )
        .unwrap();
        run(vec![
            "--db".into(),
            db.display().to_string(),
            "status".into(),
            root.display().to_string(),
        ])
        .unwrap();
        assert_eq!(count_status(&db, &root, Status::Changed), 1);
    }

    #[test]
    fn direct_dependency_changes_after_review() {
        let root = temp_root("tsx");
        let source = root.join("src/component.tsx");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(
            &source,
            "function child() {\n  return 1;\n}\n\nexport function parent() {\n  return child();\n}\n",
        )
        .unwrap();
        let db = root.join("state.sqlite3");

        run(vec![
            "--db".into(),
            db.display().to_string(),
            "scan".into(),
            root.display().to_string(),
        ])
        .unwrap();
        assert_eq!(count_status(&db, &root, Status::Blocked), 1);
        let blocked = run(vec![
            "--db".into(),
            db.display().to_string(),
            "mark".into(),
            "src/component.tsx:5".into(),
            root.display().to_string(),
        ])
        .unwrap_err();
        assert!(blocked.contains("direct dependencies are reviewed"));
        run(vec![
            "--db".into(),
            db.display().to_string(),
            "mark".into(),
            "src/component.tsx:1".into(),
            root.display().to_string(),
        ])
        .unwrap();
        run(vec![
            "--db".into(),
            db.display().to_string(),
            "mark".into(),
            "src/component.tsx:5".into(),
            root.display().to_string(),
        ])
        .unwrap();
        assert_eq!(count_status(&db, &root, Status::Reviewed), 2);

        fs::write(
            &source,
            "function child() {\n  return 2;\n}\n\nexport function parent() {\n  return child();\n}\n",
        )
        .unwrap();
        run(vec![
            "--db".into(),
            db.display().to_string(),
            "status".into(),
            root.display().to_string(),
        ])
        .unwrap();
        assert_eq!(count_status(&db, &root, Status::DependencyChanged), 1);
    }

    #[test]
    fn dependency_resolution_stays_inside_detected_project() {
        let root = temp_root("multi-project");
        let app_one = root.join("app-one");
        let app_two = root.join("app-two");
        fs::create_dir_all(app_one.join("src")).unwrap();
        fs::create_dir_all(app_two.join("src")).unwrap();
        fs::write(app_one.join("package.json"), "{}").unwrap();
        fs::write(app_two.join("package.json"), "{}").unwrap();
        fs::write(
            app_one.join("src/component.tsx"),
            "export function RefreshToken() {\n  return null;\n}\n\nexport function attemptTokenRefresh() {\n  return RefreshToken();\n}\n",
        )
        .unwrap();
        fs::write(
            app_two.join("src/auth.ts"),
            "export function RefreshToken() {\n  return null;\n}\n",
        )
        .unwrap();
        let db = root.join("state.sqlite3");

        run(vec![
            "--db".into(),
            db.display().to_string(),
            "scan".into(),
            root.display().to_string(),
        ])
        .unwrap();
        let blocked = all_review_items(&db, &root)
            .unwrap()
            .into_iter()
            .find(|item| item.symbol.name == "attemptTokenRefresh")
            .unwrap();

        assert_eq!(blocked.status, Status::Blocked);
        assert!(blocked.reason.contains("app-one/src/component.tsx:1"));
        assert!(!blocked.reason.contains("app-two/src/auth.ts"));
    }

    #[test]
    fn production_symbols_ignore_test_helper_dependencies() {
        let root = temp_root("test-helper");
        let app = root.join("app");
        fs::create_dir_all(app.join("src")).unwrap();
        fs::create_dir_all(app.join("spec")).unwrap();
        fs::write(app.join("package.json"), "{}").unwrap();
        fs::write(
            app.join("src/migration.ts"),
            "export function Migration() {\n  quote('value');\n}\n",
        )
        .unwrap();
        fs::write(
            app.join("spec/helper.test.ts"),
            "export function quote() {\n  return null;\n}\n",
        )
        .unwrap();
        let db = root.join("state.sqlite3");

        run(vec![
            "--db".into(),
            db.display().to_string(),
            "scan".into(),
            root.display().to_string(),
        ])
        .unwrap();
        let item = all_review_items(&db, &root)
            .unwrap()
            .into_iter()
            .find(|item| item.symbol.name == "Migration")
            .unwrap();

        assert_eq!(item.status, Status::Unreviewed);
    }

    #[test]
    fn ruby_bang_calls_keep_their_name() {
        let root = temp_root("ruby-bang");
        let source = root.join("app/service.rb");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(
            &source,
            "class Service\n  def call\n    persist!\n  end\n\n  def persist!\n    true\n  end\nend\n",
        )
        .unwrap();
        let db = root.join("state.sqlite3");

        run(vec![
            "--db".into(),
            db.display().to_string(),
            "scan".into(),
            root.display().to_string(),
        ])
        .unwrap();
        let item = all_review_items(&db, &root)
            .unwrap()
            .into_iter()
            .find(|item| item.symbol.display_name() == "Service.call")
            .unwrap();

        assert!(item.symbol.calls.contains(&"persist!".to_string()));
    }

    #[test]
    fn local_lambdas_do_not_block_parent_review() {
        let root = temp_root("local-lambda");
        let source = root.join("src/local.ts");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(
            &source,
            "export function parent() {\n  const helper = () => 1;\n  return helper();\n}\n",
        )
        .unwrap();
        let db = root.join("state.sqlite3");

        run(vec![
            "--db".into(),
            db.display().to_string(),
            "scan".into(),
            root.display().to_string(),
        ])
        .unwrap();
        assert_eq!(count_status(&db, &root, Status::Blocked), 0);
        run(vec![
            "--db".into(),
            db.display().to_string(),
            "mark".into(),
            "src/local.ts:1".into(),
            root.display().to_string(),
        ])
        .unwrap();
        assert_eq!(count_status(&db, &root, Status::Reviewed), 1);
    }

    #[test]
    fn react_hook_calls_do_not_block_custom_hook_review() {
        let root = temp_root("react-hooks");
        let source = root.join("src/UserContext.jsx");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(
            &source,
            "import React, { createContext, useContext, useState, useMemo } from 'react';\n\nconst UserContext = createContext(null);\n\nexport const useUser = () => useContext(UserContext);\n\nexport const UserProvider = ({ children }) => {\n  const [user, setUser] = useState(window._user);\n  const value = useMemo(() => ({ user, setUser }), [user]);\n  return <UserContext.Provider value={value}>{children}</UserContext.Provider>;\n};\n",
        )
        .unwrap();
        let db = root.join("state.sqlite3");

        run(vec![
            "--db".into(),
            db.display().to_string(),
            "scan".into(),
            root.display().to_string(),
        ])
        .unwrap();
        run(vec![
            "--db".into(),
            db.display().to_string(),
            "mark".into(),
            "src/UserContext.jsx:5".into(),
            root.display().to_string(),
        ])
        .unwrap();
        assert_eq!(count_status(&db, &root, Status::Reviewed), 1);
    }
    #[test]
    fn local_callback_declarations_do_not_become_external_dependencies() {
        let root = temp_root("local-callback");
        let source = root.join("src/useClickOutside.js");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(
            &source,
            "function onOutsideClick() {\n  return false;\n}\n\nexport default function useClickOutside(ref, onOutsideClick) {\n  const handlePointerDown = (event) => {\n    onOutsideClick(event);\n  };\n\n  document.addEventListener('mousedown', handlePointerDown);\n}\n",
        )
        .unwrap();
        let db = root.join("state.sqlite3");

        run(vec![
            "--db".into(),
            db.display().to_string(),
            "scan".into(),
            root.display().to_string(),
        ])
        .unwrap();
        run(vec![
            "--db".into(),
            db.display().to_string(),
            "mark".into(),
            "src/useClickOutside.js:5".into(),
            root.display().to_string(),
        ])
        .unwrap();
        assert_eq!(count_status(&db, &root, Status::Reviewed), 1);
    }

    #[test]
    fn local_bindings_do_not_become_external_dependencies() {
        let root = temp_root("local-bindings");
        let source = root.join("src/Component.jsx");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(
            &source,
            "function setLoading() {\n  return false;\n}\n\nexport function Component({ externalSetData }) {\n  const [loading, setLoading] = useState(false);\n  setLoading(true);\n  externalSetData([]);\n  return loading;\n}\n",
        )
        .unwrap();
        let db = root.join("state.sqlite3");

        run(vec![
            "--db".into(),
            db.display().to_string(),
            "scan".into(),
            root.display().to_string(),
        ])
        .unwrap();
        run(vec![
            "--db".into(),
            db.display().to_string(),
            "mark".into(),
            "src/Component.jsx:5".into(),
            root.display().to_string(),
        ])
        .unwrap();
        assert_eq!(count_status(&db, &root, Status::Reviewed), 1);
    }

    fn temp_root(name: &str) -> PathBuf {
        let root = env::temp_dir().join(format!(
            "rtf-{name}-{}-{}",
            std::process::id(),
            crate::util::now()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn count_status(db: &Path, root: &Path, status: Status) -> usize {
        all_review_items(db, root)
            .unwrap()
            .into_iter()
            .filter(|item| item.status == status)
            .count()
    }
}
