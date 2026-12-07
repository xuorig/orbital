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
    /// Whether the comment, or some of it, is what a reviewing agent
    /// suggested, and not all the user's own.
    pub from_review: bool,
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

    /// Moves comments on `path` to other lines. Each pair is the line a
    /// comment is on and the line it goes to. The moves happen together, so
    /// a comment can take the line that another one leaves.
    pub fn move_comments(&mut self, path: &str, moves: &[(Anchor, Anchor)]) {
        let Some(comments) = self.files.get_mut(path) else {
            return;
        };
        for comment in comments.iter_mut() {
            if let Some((_, to)) = moves.iter().find(|(from, _)| *from == comment.anchor) {
                comment.anchor = *to;
            }
        }
        comments.sort_by_key(|comment| comment.anchor);
    }

    pub fn clear(&mut self) {
        self.files.clear();
    }

    /// The review as a message for the agent: each comment under the file
    /// and line it is about, with that line quoted. The user's own come
    /// first. The ones from a reviewing agent follow, and are said to be
    /// that agent's, so that they aren't taken for the user's word.
    pub fn to_prompt(&self) -> String {
        const FROM_REVIEW: &str = "\
They come from an adversarial review of your changes by a second agent, and not from me. I accepted them, \
and may have edited them. Check each against the code before you act on it:\n";
        let (from_review, mine): (Vec<_>, Vec<_>) = self.iter().partition(|(_, comment)| comment.from_review);
        let mut prompt = String::new();
        if !mine.is_empty() {
            prompt += "Here are my review comments on your changes:\n";
            prompt += &written(&mine);
        }
        if !from_review.is_empty() {
            prompt += match mine.is_empty() {
                true => "Here are review comments on your changes. ",
                false => "\nMore comments follow. ",
            };
            prompt += FROM_REVIEW;
            prompt += &written(&from_review);
        }
        prompt.truncate(prompt.trim_end().len());
        prompt
    }
}

/// Each of `comments` under the file and line it is about, with that line
/// quoted.
fn written(comments: &[(&str, &Comment)]) -> String {
    let mut written = String::new();
    for (path, comment) in comments {
        written += &format!("\n{}\n", location(path, comment.anchor));
        let quoted = comment.quoted.trim();
        if !quoted.is_empty() {
            written += &format!("> {quoted}\n");
        }
        written += &format!("{}\n", comment.text);
    }
    written
}

/// Finds where a line has gone: the line nearest to `anchor`, on the same
/// side, whose text is `quoted`. That is `anchor` itself when the line
/// hasn't moved, and nothing when no line has that text any more.
///
/// Text that several lines share, such as a closing brace, can match the
/// wrong one of them. A blank line is found only while `anchor` is still
/// one of `lines`.
pub fn relocate(anchor: Anchor, quoted: &str, lines: &[(Anchor, &str)]) -> Option<Anchor> {
    // Blank lines are told apart only by where they are. So a blank quote
    // finds a line only while the line it was on is still among them, and
    // one that never was on any of them stays where it is.
    if quoted.trim().is_empty() && !lines.iter().any(|(other, _)| *other == anchor) {
        return None;
    }
    lines
        .iter()
        .filter(|(other, text)| other.side == anchor.side && *text == quoted)
        .map(|(other, _)| *other)
        .min_by_key(|other| other.line.abs_diff(anchor.line))
}

/// Finds where several lines of one file have gone. Each of `quotes` is a
/// line and the text it had. The answer holds, for each, the line it is on
/// now, found as [`relocate`] finds it. One whose text is gone stays put.
///
/// No two end on the same line, as long as no two started on one. Of two
/// that would, the later one stays where it was.
pub fn relocate_all(quotes: &[(Anchor, &str)], lines: &[(Anchor, &str)]) -> Vec<Anchor> {
    let mut found: Vec<Anchor> = quotes
        .iter()
        .map(|(anchor, text)| relocate(*anchor, text, lines).unwrap_or(*anchor))
        .collect();
    // One that stays where it was can be on the line another was moving
    // to, so look again until no line is shared.
    loop {
        let shared = (0..found.len()).rev().find(|&index| {
            let moved = found[index] != quotes[index].0;
            let others = found.iter().enumerate().filter(|(other, _)| *other != index);
            moved && others.into_iter().any(|(_, anchor)| *anchor == found[index])
        });
        match shared {
            Some(index) => found[index] = quotes[index].0,
            None => return found,
        }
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

    #[test]
    fn a_blank_quote_finds_a_line_only_while_its_own_is_there() {
        let new = |line| Anchor { line, side: Side::New };
        let lines = [(new(4), "fn a() {}"), (new(5), ""), (new(6), "fn b() {}"), (new(7), "")];
        // A blank line that moved is found from the line it was on.
        assert_eq!(relocate(new(6), "", &lines), Some(new(5)));
        // A line that isn't among them was never one of the blank ones.
        assert_eq!(relocate(new(40), "", &lines), None);
        assert_eq!(relocate(new(40), "  ", &lines), None);
        assert_eq!(relocate_all(&[(new(40), "")], &lines), [new(40)]);
    }

    fn comment(line: u32, side: Side, quoted: &str, text: &str) -> Comment {
        Comment {
            anchor: Anchor { line, side },
            quoted: quoted.to_string(),
            text: text.to_string(),
            from_review: false,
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
    fn lines_are_followed_by_their_text() {
        let new = |line| Anchor { line, side: Side::New };
        let quotes = [(new(2), "let x = 1;"), (new(3), "let y = 2;"), (new(9), "gone();")];

        // Two lines were added at the top, and line 3 was rewritten to hold
        // what line 3 held before by coincidence.
        let lines = [
            (new(1), "// added"),
            (new(2), "// added"),
            (new(3), "let y = 2;"),
            (new(4), "let x = 1;"),
        ];
        assert_eq!(relocate_all(&quotes, &lines), [new(4), new(3), new(9)]);
    }

    #[test]
    fn lines_that_move_together_take_each_others_places() {
        let new = |line| Anchor { line, side: Side::New };
        let quotes = [(new(1), "a"), (new(2), "b")];
        let lines = [(new(1), "added"), (new(2), "a"), (new(3), "b")];
        assert_eq!(relocate_all(&quotes, &lines), [new(2), new(3)]);

        let mut review = Review::default();
        review.set("a.rs", comment(1, Side::New, "a", "on a"));
        review.set("a.rs", comment(2, Side::New, "b", "on b"));
        review.move_comments("a.rs", &[(new(1), new(2)), (new(2), new(3))]);
        let places: Vec<_> = review.in_file("a.rs").iter().map(|c| (c.anchor.line, c.text.as_str())).collect();
        assert_eq!(places, [(2, "on a"), (3, "on b")]);
    }

    #[test]
    fn two_lines_never_end_on_the_same_line() {
        let new = |line| Anchor { line, side: Side::New };
        // Two closing braces, of which one is left.
        let quotes = [(new(4), "}"), (new(8), "}")];
        let lines = [(new(5), "}")];
        assert_eq!(relocate_all(&quotes, &lines), [new(5), new(8)]);

        // The second can't move, and it is on the line the first would take.
        let quotes = [(new(4), "a"), (new(5), "a"), (new(6), "gone")];
        let lines = [(new(6), "a")];
        assert_eq!(relocate_all(&quotes, &lines), [new(4), new(5), new(6)]);
    }

    #[test]
    fn a_line_is_found_only_on_its_own_side() {
        let old = Anchor { line: 5, side: Side::Old };
        let lines = [(Anchor { line: 5, side: Side::New }, "same"), (Anchor { line: 8, side: Side::Old }, "same")];
        assert_eq!(relocate(old, "same", &lines), Some(Anchor { line: 8, side: Side::Old }));
        assert_eq!(relocate(old, "other", &lines), None);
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

    #[test]
    fn comments_from_a_review_are_not_sent_as_the_users() {
        let suggested = |line, text| Comment { from_review: true, ..comment(line, Side::New, "", text) };
        let mut review = Review::default();
        review.set("a.rs", suggested(3, "This can overflow."));
        review.set("b.rs", suggested(9, "This is never closed."));
        let from_review = "They come from an adversarial review of your changes by a second agent, and not from me. \
I accepted them, and may have edited them. Check each against the code before you act on it:";
        let theirs = "a.rs:3\nThis can overflow.\n\nb.rs:9\nThis is never closed.";
        assert_eq!(review.to_prompt(), format!("Here are review comments on your changes. {from_review}\n\n{theirs}"));

        // The user's own come first, whatever file they are on.
        review.set("b.rs", comment(1, Side::New, "", "Name this."));
        assert_eq!(
            review.to_prompt(),
            format!(
                "Here are my review comments on your changes:\n\nb.rs:1\nName this.\n\n\
                 More comments follow. {from_review}\n\n{theirs}"
            )
        );
    }
}
