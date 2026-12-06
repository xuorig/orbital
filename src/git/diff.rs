//! One file's diff, parsed from git's unified diff format.

/// The changes to one file.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct FileDiff {
    pub hunks: Vec<Hunk>,
    /// Git found the file to be binary, so there are no hunks.
    pub binary: bool,
}

/// A run of changed lines with the unchanged lines around them.
#[derive(Debug, PartialEq, Eq)]
pub struct Hunk {
    /// The whole `@@ -1,3 +1,4 @@ fn main()` line.
    pub header: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    /// The line's number in the old file. An added line has none.
    pub old_line: Option<u32>,
    /// The line's number in the new file. A removed line has none.
    pub new_line: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

/// One row of a diff read top to bottom: a hunk's header or one of its lines.
#[derive(Debug, Clone, Copy)]
pub enum Row<'a> {
    Hunk(&'a Hunk),
    Line(&'a DiffLine),
}

impl FileDiff {
    /// The diff from top to bottom: each hunk's header, then its lines.
    pub fn rows(&self) -> impl Iterator<Item = Row<'_>> {
        self.hunks.iter().flat_map(|hunk| {
            std::iter::once(Row::Hunk(hunk)).chain(hunk.lines.iter().map(Row::Line))
        })
    }

    pub fn row_count(&self) -> usize {
        self.hunks.iter().map(|hunk| 1 + hunk.lines.len()).sum()
    }

    /// How many lines were added and how many were removed.
    pub fn line_counts(&self) -> (usize, usize) {
        let count = |kind| {
            self.hunks
                .iter()
                .flat_map(|hunk| &hunk.lines)
                .filter(|line| line.kind == kind)
                .count()
        };
        (count(LineKind::Added), count(LineKind::Removed))
    }

    /// The largest line number in the diff.
    pub fn last_line_number(&self) -> u32 {
        self.hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .flat_map(|line| [line.old_line, line.new_line])
            .flatten()
            .max()
            .unwrap_or(0)
    }
}

/// Parses the output of `git diff` for one file.
pub fn parse(text: &str) -> FileDiff {
    let mut diff = FileDiff::default();
    // The numbers of the next old and new lines, while inside a hunk.
    let mut position: Option<(u32, u32)> = None;

    for line in text.lines() {
        if let Some(start) = hunk_start(line) {
            diff.hunks.push(Hunk {
                header: line.to_string(),
                lines: Vec::new(),
            });
            position = Some(start);
            continue;
        }
        let (Some((old, new)), Some(hunk)) = (position.as_mut(), diff.hunks.last_mut()) else {
            // The lines before the first hunk describe the file.
            if line.starts_with("Binary files ") || line == "GIT binary patch" {
                diff.binary = true;
            }
            continue;
        };
        // The first character of a hunk's line says what kind it is. Some
        // tools strip the space from an empty unchanged line.
        let (kind, text) = match line.as_bytes().first() {
            None => (LineKind::Context, ""),
            Some(b' ') => (LineKind::Context, &line[1..]),
            Some(b'+') => (LineKind::Added, &line[1..]),
            Some(b'-') => (LineKind::Removed, &line[1..]),
            // "\ No newline at end of file" describes the line above it.
            Some(b'\\') => continue,
            // Anything else ends the hunk: another file's header follows.
            Some(_) => {
                position = None;
                continue;
            }
        };
        hunk.lines.push(DiffLine {
            kind,
            old_line: (kind != LineKind::Added).then_some(*old),
            new_line: (kind != LineKind::Removed).then_some(*new),
            text: text.to_string(),
        });
        if kind != LineKind::Added {
            *old += 1;
        }
        if kind != LineKind::Removed {
            *new += 1;
        }
    }
    diff
}

/// Reads the first old and new line numbers from a hunk header such as
/// `@@ -12,5 +14,6 @@ fn main()`.
fn hunk_start(line: &str) -> Option<(u32, u32)> {
    let ranges = line.strip_prefix("@@ -")?;
    let (old, rest) = ranges.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    let first = |range: &str| range.split(',').next()?.parse().ok();
    Some((first(old)?, first(new)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODIFIED: &str = "\
diff --git a/src/main.rs b/src/main.rs
index 83db48f..bf2a1c9 100644
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,4 +1,4 @@ fn main()
 fn main() {
-    println!(\"old\");
+    println!(\"new\");

 }
@@ -20,2 +20,3 @@
 last
+--- not a header
+added
\\ No newline at end of file
";

    fn numbers(hunk: &Hunk) -> Vec<(LineKind, Option<u32>, Option<u32>)> {
        hunk.lines
            .iter()
            .map(|line| (line.kind, line.old_line, line.new_line))
            .collect()
    }

    #[test]
    fn numbers_the_lines_of_each_hunk() {
        let diff = parse(MODIFIED);
        assert!(!diff.binary);
        assert_eq!(diff.hunks.len(), 2);
        assert_eq!(diff.hunks[0].header, "@@ -1,4 +1,4 @@ fn main()");
        assert_eq!(
            numbers(&diff.hunks[0]),
            vec![
                (LineKind::Context, Some(1), Some(1)),
                (LineKind::Removed, Some(2), None),
                (LineKind::Added, None, Some(2)),
                (LineKind::Context, Some(3), Some(3)),
                (LineKind::Context, Some(4), Some(4)),
            ]
        );
        assert_eq!(diff.hunks[0].lines[1].text, "    println!(\"old\");");
        assert_eq!(
            numbers(&diff.hunks[1]),
            vec![
                (LineKind::Context, Some(20), Some(20)),
                (LineKind::Added, None, Some(21)),
                (LineKind::Added, None, Some(22)),
            ]
        );
        assert_eq!(diff.hunks[1].lines[1].text, "--- not a header");
    }

    #[test]
    fn counts_rows_and_changed_lines() {
        let diff = parse(MODIFIED);
        assert_eq!(diff.row_count(), 10);
        assert_eq!(diff.rows().count(), 10);
        assert_eq!(diff.line_counts(), (3, 1));
        assert_eq!(diff.last_line_number(), 22);
    }

    #[test]
    fn reads_a_new_file() {
        let text = "\
diff --git a/notes.txt b/notes.txt
new file mode 100644
index 0000000..3b18e51
--- /dev/null
+++ b/notes.txt
@@ -0,0 +1,2 @@
+hello
+world
";
        let diff = parse(text);
        assert_eq!(
            numbers(&diff.hunks[0]),
            vec![
                (LineKind::Added, None, Some(1)),
                (LineKind::Added, None, Some(2)),
            ]
        );
    }

    #[test]
    fn keeps_the_hunks_of_a_second_file_section() {
        let text = "\
diff --git a/old.rs b/old.rs
--- a/old.rs
+++ /dev/null
@@ -1 +0,0 @@
-gone
diff --git a/new.rs b/new.rs
--- /dev/null
+++ b/new.rs
@@ -0,0 +1 @@
+here
";
        let diff = parse(text);
        assert_eq!(diff.hunks.len(), 2);
        assert_eq!(numbers(&diff.hunks[0]), vec![(LineKind::Removed, Some(1), None)]);
        assert_eq!(numbers(&diff.hunks[1]), vec![(LineKind::Added, None, Some(1))]);
    }

    #[test]
    fn recognizes_a_binary_file() {
        let text = "\
diff --git a/logo.png b/logo.png
index 1f2a3b4..5c6d7e8 100644
Binary files a/logo.png and b/logo.png differ
";
        let diff = parse(text);
        assert!(diff.binary);
        assert!(diff.hunks.is_empty());
    }

    #[test]
    fn an_empty_diff_has_no_rows() {
        assert_eq!(parse(""), FileDiff::default());
    }
}
