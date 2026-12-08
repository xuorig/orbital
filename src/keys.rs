//! Vim-style keys, turned into commands the app understands.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// What a key press asks the app to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Move(Motion),
    /// Give the screen to the selected file's diff.
    Open,
    /// Go back to the main page.
    Back,
    /// Leave the current screen. Leaving the main page quits.
    Close,
    /// Show or hide the selected file's diff on the main page.
    ToggleFold,
    NextFile,
    PreviousFile,
    Refresh,
    /// Write a comment on the selected line, or edit the one there.
    Comment,
    DeleteComment,
    DeleteAllComments,
    /// Send the review to the agent.
    Send,
    /// Have another agent review the changes, and suggest comments.
    Review,
    /// Take the suggestion on the selected line as a comment.
    Accept,
    /// Go to the next suggestion.
    NextSuggestion,
    /// Take the changes on screen as reviewed, without sending anything.
    MarkReviewed,
    /// Compare the changes with the next base.
    CycleBase,
    Quit,
}

/// What a key press does to the comment being written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    Insert(char),
    Backspace,
    DeleteWord,
    Clear,
    /// Save the comment.
    Submit,
    /// Stop writing and keep what was there before.
    Cancel,
}

/// What a key press does while a reviewer is being picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Up,
    Down,
    /// Take the reviewer with this number, counted from 1.
    Number(usize),
    /// Take the selected reviewer.
    Choose,
    /// Have the selected reviewer run with the next of its models.
    NextModel,
    PreviousModel,
    /// Have the selected reviewer put in the next of its model's efforts.
    NextEffort,
    PreviousEffort,
    /// Don't review after all.
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Down,
    Up,
    HalfPageDown,
    HalfPageUp,
    Top,
    Bottom,
}

/// Turns key presses into commands. It remembers the first key of the
/// two-key commands, `gg` and `za`.
#[derive(Default)]
pub struct Keymap {
    pending: Option<char>,
}

impl Keymap {
    pub fn command(&mut self, key: KeyEvent) -> Option<Command> {
        let pending = self.pending.take();
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

        let command = match key.code {
            KeyCode::Char('c') if ctrl => Command::Quit,
            KeyCode::Char('d') if ctrl => Command::Move(Motion::HalfPageDown),
            KeyCode::Char('u') if ctrl => Command::Move(Motion::HalfPageUp),
            _ if ctrl => return None,

            KeyCode::Char('j') | KeyCode::Down => Command::Move(Motion::Down),
            KeyCode::Char('k') | KeyCode::Up => Command::Move(Motion::Up),
            KeyCode::Char('g') if pending == Some('g') => Command::Move(Motion::Top),
            KeyCode::Char('a') if pending == Some('z') => Command::ToggleFold,
            KeyCode::Char(first @ ('g' | 'z')) => {
                self.pending = Some(first);
                return None;
            }
            KeyCode::Char('G') => Command::Move(Motion::Bottom),
            KeyCode::Tab => Command::ToggleFold,
            KeyCode::Char(']') => Command::NextFile,
            KeyCode::Char('[') => Command::PreviousFile,

            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right => Command::Open,
            KeyCode::Esc | KeyCode::Char('h') | KeyCode::Left => Command::Back,
            KeyCode::Char('q') => Command::Close,
            KeyCode::Char('r') => Command::Refresh,
            KeyCode::Char('c') => Command::Comment,
            KeyCode::Char('x') => Command::DeleteComment,
            KeyCode::Char('X') => Command::DeleteAllComments,
            KeyCode::Char('S') => Command::Send,
            KeyCode::Char('R') => Command::Review,
            KeyCode::Char('a') => Command::Accept,
            KeyCode::Char('n') => Command::NextSuggestion,
            KeyCode::Char('m') => Command::MarkReviewed,
            KeyCode::Char('b') => Command::CycleBase,
            _ => return None,
        };
        Some(command)
    }
}

/// Reads a key press while a comment is being written. Letters are text
/// here, not commands.
pub fn edit(key: KeyEvent) -> Option<Edit> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);

    let edit = match key.code {
        KeyCode::Enter => Edit::Submit,
        KeyCode::Esc => Edit::Cancel,
        KeyCode::Char('c') if ctrl => Edit::Cancel,
        KeyCode::Backspace if alt => Edit::DeleteWord,
        KeyCode::Char('w') if ctrl => Edit::DeleteWord,
        KeyCode::Char('u') if ctrl => Edit::Clear,
        KeyCode::Backspace => Edit::Backspace,
        KeyCode::Char('h') if ctrl => Edit::Backspace,
        KeyCode::Char(character) if !ctrl && !alt => Edit::Insert(character),
        _ => return None,
    };
    Some(edit)
}

/// Reads a key press while a reviewer is being picked.
pub fn pick(key: KeyEvent) -> Option<Pick> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let pick = match key.code {
        KeyCode::Char('c') if ctrl => Pick::Cancel,
        _ if ctrl => return None,
        KeyCode::Char('j') | KeyCode::Down => Pick::Down,
        KeyCode::Char('k') | KeyCode::Up => Pick::Up,
        KeyCode::Enter => Pick::Choose,
        KeyCode::Esc | KeyCode::Char('q') => Pick::Cancel,
        KeyCode::Char(digit @ '1'..='9') => Pick::Number(digit as usize - '0' as usize),
        KeyCode::Char('m') => Pick::NextModel,
        KeyCode::Char('M') => Pick::PreviousModel,
        KeyCode::Char('e') => Pick::NextEffort,
        KeyCode::Char('E') => Pick::PreviousEffort,
        _ => return None,
    };
    Some(pick)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_pick_a_reviewer() {
        let plain = |key| KeyEvent::new(key, KeyModifiers::NONE);
        assert_eq!(pick(plain(KeyCode::Char('j'))), Some(Pick::Down));
        assert_eq!(pick(plain(KeyCode::Up)), Some(Pick::Up));
        assert_eq!(pick(plain(KeyCode::Char('2'))), Some(Pick::Number(2)));
        assert_eq!(pick(plain(KeyCode::Char('0'))), None);
        assert_eq!(pick(plain(KeyCode::Enter)), Some(Pick::Choose));
        assert_eq!(pick(plain(KeyCode::Esc)), Some(Pick::Cancel));
        // A letter goes on to the next model or effort, and its capital
        // goes back.
        assert_eq!(pick(plain(KeyCode::Char('m'))), Some(Pick::NextModel));
        assert_eq!(pick(plain(KeyCode::Char('M'))), Some(Pick::PreviousModel));
        assert_eq!(pick(plain(KeyCode::Char('e'))), Some(Pick::NextEffort));
        assert_eq!(pick(plain(KeyCode::Char('E'))), Some(Pick::PreviousEffort));
        // Other keys do nothing, and don't reach the page behind.
        assert_eq!(pick(plain(KeyCode::Char('S'))), None);
    }

    fn press(keymap: &mut Keymap, key: char) -> Option<Command> {
        keymap.command(KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE))
    }

    #[test]
    fn two_gs_go_to_the_top() {
        let mut keymap = Keymap::default();
        assert_eq!(press(&mut keymap, 'g'), None);
        assert_eq!(press(&mut keymap, 'g'), Some(Command::Move(Motion::Top)));
    }

    #[test]
    fn another_key_cancels_a_pending_g() {
        let mut keymap = Keymap::default();
        assert_eq!(press(&mut keymap, 'g'), None);
        assert_eq!(press(&mut keymap, 'j'), Some(Command::Move(Motion::Down)));
        assert_eq!(press(&mut keymap, 'g'), None);
    }

    #[test]
    fn za_and_tab_fold() {
        let mut keymap = Keymap::default();
        assert_eq!(press(&mut keymap, 'z'), None);
        assert_eq!(press(&mut keymap, 'a'), Some(Command::ToggleFold));
        // An a with no z before it accepts a suggestion.
        assert_eq!(press(&mut keymap, 'a'), Some(Command::Accept));
        let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(keymap.command(tab), Some(Command::ToggleFold));
        // A g doesn't complete a z.
        assert_eq!(press(&mut keymap, 'z'), None);
        assert_eq!(press(&mut keymap, 'g'), None);
        assert_eq!(press(&mut keymap, 'g'), Some(Command::Move(Motion::Top)));
    }

    #[test]
    fn control_changes_what_a_letter_means() {
        let mut keymap = Keymap::default();
        let ctrl_d = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
        assert_eq!(keymap.command(ctrl_d), Some(Command::Move(Motion::HalfPageDown)));
        assert_eq!(press(&mut keymap, 'd'), None);
        let ctrl_j = KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL);
        assert_eq!(keymap.command(ctrl_j), None);
    }

    #[test]
    fn letters_are_text_while_writing_a_comment() {
        let plain = |key| KeyEvent::new(key, KeyModifiers::NONE);
        assert_eq!(edit(plain(KeyCode::Char('q'))), Some(Edit::Insert('q')));
        assert_eq!(edit(plain(KeyCode::Char('S'))), Some(Edit::Insert('S')));
        assert_eq!(edit(plain(KeyCode::Enter)), Some(Edit::Submit));
        assert_eq!(edit(plain(KeyCode::Esc)), Some(Edit::Cancel));
        let ctrl_w = KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL);
        assert_eq!(edit(ctrl_w), Some(Edit::DeleteWord));
        let ctrl_q = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL);
        assert_eq!(edit(ctrl_q), None);
    }
}
