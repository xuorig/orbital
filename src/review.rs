//! The comments of a review, and the message that sends them to the agent.
//!
//! Nothing here knows about git or the terminal: a comment is tied to a
//! path and a line number, however those were found.

use std::collections::BTreeMap;

/// Which version of a file a line number counts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Side {
    /// The file as of the last commit. Removed lines are numbered here.
    Old,
    /// The file as it is now.
    New,
}

/// The line a comment is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Anchor {
    pub line: u32,
    pub side: Side,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub anchor: Anchor,
    /// The line's text when the comment was written, quoted to the agent so
    /// it can find the line even after the numbers shift.
    pub quoted: String,
    pub text: String,
}

/// The comments written so far, by file. Each line has at most one.
#[derive(Debug, Default)]
pub struct Review {
    /// Each file's comments, in line order.
    files: BTreeMap<String, Vec<Comment>>,
}

impl Review {
    pub fn len(&self) -> usize {
        self.files.values().map(Vec::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The comments on one file, in line order.
    pub fn in_file(&self, path: &str) -> &[Comment] {
        self.files.get(path).map_or(&[], Vec::as_slice)
    }

    pub fn get(&self, path: &str, anchor: Anchor) -> Option<&Comment> {
        self.in_file(path).iter().find(|comment| comment.anchor == anchor)
    }

    /// Every comment with the path of its file, by path and then by line.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Comment)> {
        self.files
            .iter()
            .flat_map(|(path, comments)| comments.iter().map(move |comment| (path.as_str(), comment)))
    }

    /// Adds a comment, in place of any other on the same line.
    pub fn set(&mut self, path: &str, comment: Comment) {
        let comments = self.files.entry(path.to_string()).or_default();
        comments.retain(|other| other.anchor != comment.anchor);
        let index = comments.partition_point(|other| other.anchor < comment.anchor);
        comments.insert(index, comment);
    }

    pub fn remove(&mut self, path: &str, anchor: Anchor) {
        if let Some(comments) = self.files.get_mut(path) {
            comments.retain(|comment| comment.anchor != anchor);
            if comments.is_empty() {
                self.files.remove(path);
            }
        }
    }

    pub fn clear(&mut self) {
        self.files.clear();
    }

    /// The review as a message for the agent: each comment under the file
    /// and line it is about, with that line quoted.
    pub fn to_prompt(&self) -> String {
        let mut prompt = String::from("Here are my review comments on your changes:\n");
        for (path, comment) in self.iter() {
            prompt += &format!("\n{}\n", location(path, comment.anchor));
            let quoted = comment.quoted.trim();
            if !quoted.is_empty() {
                prompt += &format!("> {quoted}\n");
            }
            prompt += &format!("{}\n", comment.text);
        }
        prompt.truncate(prompt.trim_end().len());
        prompt
    }
}

/// Where a comment is, as `path:line`. A line that was removed says so,
/// because its number counts in the old file.
pub fn location(path: &str, anchor: Anchor) -> String {
    match anchor.side {
        Side::New => format!("{path}:{}", anchor.line),
        Side::Old => format!("{path}:{} (removed line)", anchor.line),
    }
}

/// A count of comments in words, such as "1 comment".
pub fn comment_count(count: usize) -> String {
    match count {
        1 => "1 comment".to_string(),
        count => format!("{count} comments"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(line: u32, side: Side, quoted: &str, text: &str) -> Comment {
        Comment {
            anchor: Anchor { line, side },
            quoted: quoted.to_string(),
            text: text.to_string(),
        }
    }

    #[test]
    fn keeps_one_comment_per_line_in_line_order() {
        let mut review = Review::default();
        review.set("a.rs", comment(9, Side::New, "", "nine"));
        review.set("a.rs", comment(2, Side::New, "", "two"));
        review.set("a.rs", comment(9, Side::New, "", "nine again"));
        review.set("a.rs", comment(9, Side::Old, "", "old nine"));

        let texts: Vec<_> = review.in_file("a.rs").iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, ["two", "old nine", "nine again"]);
        assert_eq!(review.len(), 3);
    }

    #[test]
    fn removing_the_last_comment_empties_the_review() {
        let mut review = Review::default();
        let anchor = Anchor { line: 1, side: Side::New };
        review.set("a.rs", comment(1, Side::New, "", "one"));
        assert!(review.get("a.rs", anchor).is_some());

        review.remove("a.rs", anchor);
        assert!(review.is_empty());
        assert!(review.in_file("a.rs").is_empty());
    }

    #[test]
    fn writes_each_comment_under_its_file_and_line() {
        let mut review = Review::default();
        review.set("src/main.rs", comment(12, Side::New, "    let x = 1;", "Name this."));
        review.set("src/main.rs", comment(4, Side::Old, "use old;", "Why remove it?"));
        review.set("README.md", comment(1, Side::New, "", "Add a title."));

        assert_eq!(
            review.to_prompt(),
            "\
Here are my review comments on your changes:

README.md:1
Add a title.

src/main.rs:4 (removed line)
> use old;
Why remove it?

src/main.rs:12
> let x = 1;
Name this."
        );
    }
}
