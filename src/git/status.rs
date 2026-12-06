//! The list of changed files, parsed from `git status --porcelain=v1 -z`.

/// One file that differs from the last commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    /// The path from the root of the work tree.
    pub path: String,
    /// The path the file had before, when git reports a rename.
    pub old_path: Option<String>,
    pub status: Status,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Added,
    Modified,
    Deleted,
    Renamed,
    Untracked,
    Conflicted,
}

/// Parses the output of `git status --porcelain=v1 -z`. Each entry is two
/// status letters, a space and a path, and ends with a NUL. A renamed or
/// copied entry is followed by one more NUL-ended field: the original path.
pub fn parse(output: &str) -> Vec<FileChange> {
    let mut changes = Vec::new();
    let mut fields = output.split('\0');
    while let Some(entry) = fields.next() {
        let (Some(code), Some(path)) = (entry.get(..2), entry.get(3..)) else {
            continue;
        };
        let old_path = if code.contains(['R', 'C']) {
            fields.next().map(str::to_string)
        } else {
            None
        };
        let status = status_of(code);
        changes.push(FileChange {
            path: path.to_string(),
            // A copy leaves the original in place, so only a rename has an
            // old path worth showing.
            old_path: old_path.filter(|_| status == Status::Renamed),
            status,
        });
    }
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    changes
}

/// Reduces git's two letters, one for the index and one for the work tree,
/// to a single status for the file compared with the last commit.
fn status_of(code: &str) -> Status {
    match code {
        "??" => Status::Untracked,
        "AA" | "DD" => Status::Conflicted,
        _ if code.contains('U') => Status::Conflicted,
        _ if code.contains('D') => Status::Deleted,
        _ if code.contains('R') => Status::Renamed,
        _ if code.contains(['A', 'C']) => Status::Added,
        _ => Status::Modified,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(path: &str, status: Status) -> FileChange {
        FileChange {
            path: path.to_string(),
            old_path: None,
            status,
        }
    }

    #[test]
    fn parses_each_status_and_sorts_by_path() {
        let output = " M src/main.rs\0A  new.rs\0 D gone.rs\0?? notes.txt\0UU both.rs\0MM twice.rs\0";
        assert_eq!(
            parse(output),
            vec![
                change("both.rs", Status::Conflicted),
                change("gone.rs", Status::Deleted),
                change("new.rs", Status::Added),
                change("notes.txt", Status::Untracked),
                change("src/main.rs", Status::Modified),
                change("twice.rs", Status::Modified),
            ]
        );
    }

    #[test]
    fn reads_the_original_path_of_a_rename() {
        let output = "R  new name.rs\0old name.rs\0 M after.rs\0";
        assert_eq!(
            parse(output),
            vec![
                change("after.rs", Status::Modified),
                FileChange {
                    path: "new name.rs".to_string(),
                    old_path: Some("old name.rs".to_string()),
                    status: Status::Renamed,
                },
            ]
        );
    }

    #[test]
    fn empty_output_means_no_changes() {
        assert_eq!(parse(""), vec![]);
    }
}
