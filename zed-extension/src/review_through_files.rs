use zed::{LanguageServerId, Result};
use zed_extension_api::{self as zed};

struct ReviewThroughFilesExtension;

impl zed::Extension for ReviewThroughFilesExtension {
    fn new() -> Self {
        Self
    }

    fn language_server_command(
        &mut self,
        _language_server_id: &LanguageServerId,
        worktree: &zed::Worktree,
    ) -> Result<zed::Command> {
        let rtf = worktree
            .which("rtf")
            .or_else(|| worktree.which("review-through-files"))
            .ok_or_else(|| {
                "Could not find `rtf` on PATH. Run `cargo install --path .` from the review-through-files repository.".to_string()
            })?;

        Ok(zed::Command {
            command: rtf,
            args: vec!["lsp".to_string(), worktree.root_path()],
            env: Default::default(),
        })
    }
}

zed::register_extension!(ReviewThroughFilesExtension);
