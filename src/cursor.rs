//! The selected row of a list that may be taller than its window.

/// A selected row, and the first row the window shows.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub selected: usize,
    pub offset: usize,
}

impl Cursor {
    /// Moves the selection by `delta` rows, stopping at either end of a
    /// list of `len` rows.
    pub fn move_by(&mut self, delta: isize, len: usize) {
        self.move_to(self.selected.saturating_add_signed(delta), len);
    }

    /// Selects `row`, or the last row when the list is shorter than that.
    pub fn move_to(&mut self, row: usize, len: usize) {
        self.selected = row.min(len.saturating_sub(1));
    }

    /// Scrolls by the least amount that shows the selected row in a window
    /// of `height` rows, without scrolling past the end of the list.
    pub fn fit(&mut self, height: usize, len: usize) {
        if self.selected < self.offset {
            self.offset = self.selected;
        } else if height > 0 && self.selected >= self.offset + height {
            self.offset = self.selected + 1 - height;
        }
        self.offset = self.offset.min(len.saturating_sub(height));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_at_both_ends() {
        let mut cursor = Cursor::default();
        cursor.move_by(-1, 5);
        assert_eq!(cursor.selected, 0);
        cursor.move_by(3, 5);
        assert_eq!(cursor.selected, 3);
        cursor.move_by(10, 5);
        assert_eq!(cursor.selected, 4);
        cursor.move_to(usize::MAX, 0);
        assert_eq!(cursor.selected, 0);
    }

    #[test]
    fn scrolls_only_as_far_as_needed() {
        let mut cursor = Cursor::default();
        cursor.move_to(2, 20);
        cursor.fit(5, 20);
        assert_eq!(cursor.offset, 0);

        cursor.move_to(7, 20);
        cursor.fit(5, 20);
        assert_eq!(cursor.offset, 3);

        cursor.move_to(1, 20);
        cursor.fit(5, 20);
        assert_eq!(cursor.offset, 1);
    }

    #[test]
    fn fills_the_window_when_the_list_shrinks() {
        let mut cursor = Cursor { selected: 19, offset: 15 };
        cursor.move_to(19, 8);
        cursor.fit(5, 8);
        assert_eq!(cursor, Cursor { selected: 7, offset: 3 });
    }
}
