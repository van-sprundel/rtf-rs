# review-through-files

small workspace-level CLI for remembering which code symbols you have manually reviewed.

I needed a way to know which code hunks I've been through manually.

## Examples

```sh
./rtf init /repo
./rtf scan /repo
./rtf status /repo
./rtf status /repo --json
./rtf next /repo
./rtf next /repo --json
./rtf mark path/to/file.rb:42 /repo
./rtf mark path/to/file.rb:42 /repo --json
./rtf why-stale path/to/file.rb:42 /repo
./rtf why-stale path/to/file.rb:42 /repo --json
```

State lives in:

```sh
~/.local/share/review-through-files/workspaces/<workspace-id>.sqlite3
```

## What Counts As Reviewed

A reviewed item is a code symbol: function, method, class, module, or component. The tool stores a hash of the symbol body. If the body changes, the symbol becomes `changed`.

When a symbol is marked reviewed, the tool also snapshots hashes for direct callees it can resolve by name. If one of those callees changes later, the symbol becomes `dependency_changed`.

## Language Support

We use tree-sitter to parse through a language. Since functions can call each other, it is useful to know where code lives.

Tree-sitter makes it easier for us to add languages when needed. Right now it just lives under `src/scanner/`, and should only require one query for now.

## Development

```sh
cargo test
cargo fmt -- --check
```
