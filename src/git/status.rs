//! The list of changed files, parsed from `git diff --name-status -z`.

/// One file that differs from the base the changes are read against.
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

/// Parses the output of `git diff --name-status -z`, keeping git's order.
/// Each entry is a status, such as `M` or `R087`, and a path, each ended by
/// a NUL. A rename or a copy has two paths: the original, then the new one.
pub fn parse(output: &str) -> Vec<FileChange> {
    let mut changes = Vec::new();
    let mut fields = output.split('\0');
    while let Some(code) = fields.next() {
        let Some(letter) = code.chars().next() else {
            continue;
        };
        let two_paths = matches!(letter, 'R' | 'C');
        let first = fields.next();
        let (old_path, path) = if two_paths { (first, fields.next()) } else { (None, first) };
        let Some(path) = path else {
            break;
        };
        let status = match letter {
            'A' | 'C' => Status::Added,
            'D' => Status::Deleted,
            'R' => Status::Renamed,
            'U' => Status::Conflicted,
            _ => Status::Modified,
        };
        changes.push(FileChange {
            path: path.to_string(),
            // A copy leaves the original in place, so only a rename has an
            // old path worth showing.
            old_path: old_path.filter(|_| status == Status::Renamed).map(str::to_string),
            status,
        });
    }
    changes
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
    fn parses_each_status_in_git_order() {
        let output = "M\0src/main.rs\0A\0new.rs\0D\0gone.rs\0T\0link\0U\0both.rs\0C100\0a.rs\0copy.rs\0";
        assert_eq!(
            parse(output),
            vec![
                change("src/main.rs", Status::Modified),
                change("new.rs", Status::Added),
                change("gone.rs", Status::Deleted),
                change("link", Status::Modified),
                change("both.rs", Status::Conflicted),
                change("copy.rs", Status::Added),
            ]
        );
    }

    #[test]
    fn reads_the_original_path_of_a_rename() {
        let output = "R087\0old name.rs\0new name.rs\0M\0after.rs\0";
        assert_eq!(
            parse(output),
            vec![
                FileChange {
                    path: "new name.rs".to_string(),
                    old_path: Some("old name.rs".to_string()),
                    status: Status::Renamed,
                },
                change("after.rs", Status::Modified),
            ]
        );
    }

    #[test]
    fn empty_output_means_no_changes() {
        assert_eq!(parse(""), vec![]);
    }
}
