//! The sheet stack, and the sheets the user quit.

use super::*;

/// Sheet stack = all open sheets, last = active. Modeled on VisiData's `vd.sheets`.
pub struct Sheets {
    stack: Vec<Sheet>,
    /// Data sheets the user quit, oldest first (VisiData's `allSheets` less
    /// the stack): `gS` lists them, and its `<CR>` opens one again (S-46 B5).
    closed: Vec<Sheet>,
    next_id: SheetId,
}

impl Sheets {
    pub fn new(initial: Sheet) -> Self {
        let next_id = initial.id + 1;
        Self { stack: vec![initial], closed: Vec::new(), next_id }
    }

    #[expect(clippy::expect_used, reason = "`pop` never removes the last sheet")]
    pub fn active(&self) -> &Sheet {
        self.stack.last().expect("sheet stack never empty while running")
    }
    #[expect(clippy::expect_used, reason = "`pop` never removes the last sheet")]
    pub fn active_mut(&mut self) -> &mut Sheet {
        self.stack.last_mut().expect("sheet stack never empty while running")
    }
    pub fn len(&self) -> usize {
        self.stack.len()
    }
    pub fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }
    /// The id `alloc_id` hands out next.
    pub fn next_id(&self) -> SheetId {
        self.next_id
    }
    pub fn alloc_id(&mut self) -> SheetId {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
    pub fn push(&mut self, s: Sheet) {
        self.stack.push(s);
    }
    /// Pop the active sheet. Returns true if a sheet was popped. Last sheet is left in place
    /// so that App's `quit` flag is the only path to actually ending the session.
    pub fn pop(&mut self) -> bool {
        if self.stack.len() > 1 {
            self.stack.pop();
            true
        } else {
            false
        }
    }
    /// `q`: [`Self::pop`], keeping a data sheet (not a sheet list, columns,
    /// undo, macros, options or memos sheet) for [`Self::reopen`], as VisiData does.
    pub fn close(&mut self) -> bool {
        if self.stack.len() < 2 {
            return false;
        }
        if let Some(s) = self.stack.pop() {
            let meta = matches!(
                s.origin,
                Origin::SheetSwitcher { .. }
                    | Origin::Columns { .. }
                    | Origin::UndoTree { .. }
                    | Origin::Macros
                    | Origin::Options
                    | Origin::Memos
                    | Origin::CommandLog { .. }
            );
            if !meta {
                self.closed.push(s);
            }
        }
        true
    }
    /// `gU`: the sheet [`Self::close`] kept last, back on top.
    pub fn reopen_last(&mut self) -> bool {
        match self.closed.pop() {
            Some(s) => {
                self.stack.push(s);
                true
            }
            None => false,
        }
    }
    /// `Q`: sheet `id` is not kept for [`Self::reopen`].
    pub fn forget_closed(&mut self, id: SheetId) {
        self.closed.retain(|s| s.id != id);
    }
    /// A sheet [`Self::close`] kept, back on top of the stack.
    pub fn reopen(&mut self, id: SheetId) -> bool {
        let Some(pos) = self.closed.iter().position(|s| s.id == id) else {
            return false;
        };
        let s = self.closed.remove(pos);
        self.stack.push(s);
        true
    }
    /// The sheet with number `n`, from 1: its place among the open sheets in
    /// the order they were opened. A sheets list has no number.
    pub fn numbered(&self, n: usize) -> Option<SheetId> {
        self.numbers().get(n.checked_sub(1)?).copied()
    }
    /// The open sheets' ids in number order.
    pub fn numbers(&self) -> Vec<SheetId> {
        let listed =
            self.stack.iter().filter(|s| !matches!(s.origin, Origin::SheetSwitcher { .. }));
        let mut ids: Vec<SheetId> = listed.map(|s| s.id).collect();
        ids.sort_unstable(); // ids are handed out as sheets open
        ids
    }
    /// `g>`: `new` takes the place of sheet `old`, which is kept as
    /// [`Self::close`] keeps it. False: `old` is not on the stack.
    pub fn replace(&mut self, old: SheetId, new: Sheet) -> bool {
        let Some(slot) = self.stack.iter_mut().find(|s| s.id == old) else {
            return false;
        };
        self.closed.push(std::mem::replace(slot, new));
        true
    }
    /// Iterate sheets by `(id, name, kind)` for the sheet-switcher view;
    /// `all` (`gS`): the closed ones after the stack.
    pub fn summaries(&self, all: bool) -> impl Iterator<Item = (SheetId, &str, SourceKind)> + '_ {
        let closed = self.closed.iter().filter(move |_| all);
        (self.stack.iter().chain(closed)).map(|s| (s.id, s.name.as_str(), s.kind))
    }
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Sheet> {
        self.stack.iter()
    }
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Sheet> {
        self.stack.iter_mut()
    }
    /// The sheet with `id`, on the stack or quit (a freq sheet still dives
    /// to a quit source, as VisiData's).
    pub fn find_any(&self, id: SheetId) -> Option<&Sheet> {
        (self.stack.iter().chain(&self.closed)).find(|s| s.id == id)
    }
    /// The open sheet with `id`.
    pub fn find_by_id(&self, id: SheetId) -> Option<&Sheet> {
        self.stack.iter().find(|s| s.id == id)
    }
    pub fn find_by_id_mut(&mut self, id: SheetId) -> Option<&mut Sheet> {
        self.stack.iter_mut().find(|s| s.id == id)
    }
    /// Move the sheet with `id` to the top. Noop if already active or missing.
    pub fn switch_to(&mut self, id: SheetId) -> bool {
        let Some(pos) = self.stack.iter().position(|s| s.id == id) else {
            return false;
        };
        if pos == self.stack.len() - 1 {
            return true;
        }
        let s = self.stack.remove(pos);
        self.stack.push(s);
        true
    }
}
