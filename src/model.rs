use crate::util::stable_key;

#[derive(Clone, Debug)]
pub struct Symbol {
    pub project: String,
    pub path: String,
    pub name: String,
    pub kind: String,
    pub scope: String,
    pub start_line: usize,
    pub end_line: usize,
    pub body_hash: String,
    pub calls: Vec<String>,
}

impl Symbol {
    pub fn key(&self) -> String {
        stable_key(
            &self.project,
            &self.path,
            &self.scope,
            &self.name,
            &self.kind,
            self.start_line,
        )
    }

    pub fn display_name(&self) -> String {
        if self.scope.is_empty() {
            self.name.clone()
        } else {
            format!("{}.{}", self.scope, self.name)
        }
    }
}

#[derive(Clone, Debug)]
pub struct ReviewItem {
    pub symbol: Symbol,
    pub status: Status,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Reviewed,
    Unreviewed,
    Blocked,
    Changed,
    DependencyChanged,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Reviewed => "reviewed",
            Status::Unreviewed => "unreviewed",
            Status::Blocked => "blocked",
            Status::Changed => "changed",
            Status::DependencyChanged => "dependency_changed",
        }
    }
}
