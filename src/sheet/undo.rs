//! Undo history as a tree (S-20): a change after `U` starts a branch instead
//! of dropping the redo states. Every state is a node; the current one is
//! the live sheet, the others hold a [`Snapshot`].

use std::collections::BTreeMap;
use std::time::SystemTime;

use super::*;

/// Everything `U` restores.
#[derive(Clone)]
pub struct Snapshot {
    pub plan: LazyFrame,
    pub view: View,
    pub steps: Vec<PlanStep>,
    pub lineage: Option<Arc<Lineage>>,
    /// It counts the parent's rows, and a refresh changes the parent.
    pub count_shortcut: Option<LazyFrame>,
    /// `None` on a source sheet: its base outlives an undo, as `:save` may
    /// have replaced the file that the snapshot scans.
    copied: Option<Copied>,
}

/// What a derived sheet's first edit sets; all `None` while it has no edit.
#[derive(Clone, Default)]
struct Copied {
    memory_base: Option<LazyFrame>,
    join_sources: Option<Arc<join::JoinSources>>,
    uncopied: Option<Arc<(LazyFrame, Vec<PlanStep>)>>,
}

/// States kept per sheet; the oldest off-path branch goes first.
const UNDO_MAX: usize = 100;

#[derive(Clone)]
struct Node {
    /// `None` for the current state: the sheet itself holds it.
    /// Shared, as each job clones the sheet and so the tree.
    snap: Option<Arc<Snapshot>>,
    parent: Option<u64>,
    /// The child `R` goes to: the one last made or come back from.
    redo: Option<u64>,
    made_at: SystemTime,
}

/// Node ids count up as states are made, so id order is time order.
#[derive(Clone)]
pub struct UndoTree {
    nodes: BTreeMap<u64, Node>,
    current: u64,
}

impl Default for UndoTree {
    fn default() -> Self {
        let root = Node { snap: None, parent: None, redo: None, made_at: SystemTime::now() };
        Self { nodes: BTreeMap::from([(0, root)]), current: 0 }
    }
}

/// One row of `:undotree`.
pub struct UndoState {
    pub id: u64,
    pub parent: Option<u64>,
    /// Steps from the first state kept.
    pub depth: usize,
    pub made_at: SystemTime,
    /// What changed from the parent state.
    pub label: String,
    pub current: bool,
}

impl UndoTree {
    fn path(&self, mut id: u64) -> Vec<u64> {
        let mut out = vec![id];
        while let Some(p) = self.nodes[&id].parent {
            out.push(p);
            id = p;
        }
        out
    }

    /// The current state's distance from the oldest kept one: `U`s to get there.
    pub fn depth(&self) -> usize {
        self.path(self.current).len() - 1
    }

    pub fn current(&self) -> u64 {
        self.current
    }

    #[expect(clippy::expect_used, reason = "tree invariant: the current node and its path exist")]
    fn evict(&mut self) {
        while self.nodes.len() > UNDO_MAX {
            let on_path = self.path(self.current);
            let leaf = self.nodes.keys().copied().find(|id| {
                !on_path.contains(id) && !self.nodes.values().any(|n| n.parent == Some(*id))
            });
            let gone = match leaf {
                Some(id) => id,
                // one line of states: the oldest goes, its child is the new root
                None => *on_path.last().expect("path has the root"),
            };
            let node = self.nodes.remove(&gone).expect("listed");
            for n in self.nodes.values_mut() {
                if n.parent == Some(gone) {
                    n.parent = None;
                }
            }
            if let Some(p) = node.parent {
                let last =
                    self.nodes.iter().filter(|(_, n)| n.parent == Some(p)).map(|(id, _)| *id).max();
                let parent = self.nodes.get_mut(&p).expect("parent kept");
                if parent.redo == Some(gone) {
                    parent.redo = last;
                }
            }
        }
    }
}

impl Sheet {
    /// Run `change` on how columns look, as [`Sheet::keep_display_change`].
    pub fn display_change<T>(&mut self, change: impl FnOnce(&mut Self) -> T) -> T {
        let before = self.snapshot();
        let out = change(self);
        self.keep_display_change(before);
        out
    }

    /// After a change to how columns look: one undo state back to `before`
    /// when it moved a format (`column_formats`) or a set width
    /// (`width_set`); none when it failed or changed nothing. VisiData undoes
    /// widths but not `fmtstr`; vdrs undoes both (S-36, S-61, 2026-11-27).
    pub fn keep_display_change(&mut self, before: Snapshot) {
        let (v, b) = (&self.view, &before.view);
        if v.column_formats != b.column_formats
            || v.width_set != b.width_set
            || v.row_height != b.row_height
        {
            self.push_undo(before);
        }
    }

    /// Remember the current plan/view for `U` before a change.
    pub fn checkpoint(&mut self) {
        self.push_undo(self.snapshot());
    }

    /// The current undo state's id, for [`Sheet::undo_selection_since`].
    pub fn undo_mark(&self) -> u64 {
        self.state.undo.current
    }

    /// Whether undo state `id` is the current one or one `U` goes back to;
    /// `None`: it is no longer kept.
    pub fn undo_applied(&self, id: u64) -> Option<bool> {
        let t = &self.state.undo;
        t.nodes.contains_key(&id).then(|| t.path(t.current).contains(&id))
    }

    /// States `U` goes back to that were saved after `mark` get `selected`:
    /// a ranged command (S-26 B) ran with its rows as a stand-in selection.
    pub fn undo_selection_since(&mut self, mark: u64, selected: &Arc<super::Selection>) {
        let t = &mut self.state.undo;
        let mut at = t.current;
        while at != mark {
            let Some(n) = t.nodes.get_mut(&at) else {
                return;
            };
            let parent = n.parent;
            if let Some(p) = parent.and_then(|p| t.nodes.get_mut(&p))
                && let Some(snap) = p.snap.as_mut()
            {
                Arc::make_mut(snap).view.selected = selected.clone();
            }
            match parent {
                Some(p) => at = p,
                None => return,
            }
        }
    }

    /// `snap` (taken before a change) is the state `U` goes back to; the
    /// sheet as it is now becomes a new state. A change after `U` branches.
    #[expect(clippy::expect_used, reason = "tree invariant: the current node and its path exist")]
    pub fn push_undo(&mut self, snap: Snapshot) {
        let t = &mut self.state.undo;
        let id = t.nodes.keys().next_back().expect("never empty") + 1;
        let cur = t.nodes.get_mut(&t.current).expect("current kept");
        cur.snap = Some(Arc::new(snap));
        cur.redo = Some(id);
        let node =
            Node { snap: None, parent: Some(t.current), redo: None, made_at: SystemTime::now() };
        t.nodes.insert(id, node);
        t.current = id;
        t.evict();
    }

    /// `f` as one undo step; on an error, the sheet as it was.
    pub(super) fn undo_step<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        let before = self.snapshot();
        let done = f(self);
        match done {
            Ok(_) => self.push_undo(before),
            Err(_) => self.restore(before),
        }
        done
    }

    /// The state as it is now. A derived sheet whose rows are copied but not
    /// edited yet gives its state before the copy, which has the same rows:
    /// an edit copies first, and undo then takes the copy away too.
    pub fn snapshot(&self) -> Snapshot {
        let state = &self.state;
        let uncopied = state.uncopied.as_deref().filter(|_| state.steps.is_empty());
        let (plan, steps) = match uncopied {
            Some((plan, steps)) => (plan, steps),
            None => (&self.plan, &state.steps),
        };
        let copied = match uncopied {
            Some(_) => Copied::default(),
            None => Copied {
                memory_base: state.memory_base.clone(),
                join_sources: state.join_sources.clone(),
                uncopied: state.uncopied.clone(),
            },
        };
        Snapshot {
            plan: plan.clone(),
            view: self.view.clone(),
            steps: steps.clone(),
            lineage: self.state.lineage.clone(),
            count_shortcut: self.state.count_shortcut.clone(),
            copied: (!self.is_source()).then_some(copied),
        }
    }

    /// No copied rows: the sheet replays from its derivation. Returns the
    /// steps it had before the copy.
    pub(super) fn drop_copied(&mut self) -> Vec<PlanStep> {
        let uncopied = self.state.uncopied.take();
        self.set_copied(Copied::default());
        uncopied.map(|u| u.1.clone()).unwrap_or_default()
    }

    fn set_copied(&mut self, copied: Copied) {
        self.state.memory_base = copied.memory_base;
        self.state.join_sources = copied.join_sources;
        self.state.uncopied = copied.uncopied;
    }

    /// Back to `snap`, with no undo step; the rows may differ, so recount.
    pub(crate) fn restore(&mut self, snap: Snapshot) {
        // measured widths only grow within a view: a set width going back
        // (`_` undone) measures again
        if self.view.width_set != snap.view.width_set {
            self.reset_widths();
        }
        self.plan = snap.plan;
        self.view = snap.view;
        self.state.steps = snap.steps;
        self.state.lineage = snap.lineage;
        self.state.count_shortcut = snap.count_shortcut;
        if let Some(copied) = snap.copied {
            self.set_copied(copied);
        }
        self.invalidate(Reason::Rows);
    }

    /// `U` (`undo = true`): the parent state; `R`: the child last made or
    /// come back from. False when there is none.
    pub fn time_travel(&mut self, undo: bool) -> bool {
        let t = &self.state.undo;
        let node = &t.nodes[&t.current];
        match if undo { node.parent } else { node.redo } {
            Some(id) => self.goto_state(id),
            None => false,
        }
    }

    /// `:earlier n` / `:later n` (`n < 0`): `n` states back or on in the
    /// order they were made, whichever branch they're on. False at the end.
    pub fn time_walk(&mut self, n: i64) -> bool {
        let t = &self.state.undo;
        let ids = t.nodes.keys().copied();
        let target = if n >= 0 {
            let before: Vec<u64> = ids.filter(|id| *id < t.current).collect();
            before
                .len()
                .checked_sub(n.max(1) as usize)
                .map_or(before.first(), |i| before.get(i))
                .copied()
        } else {
            let after: Vec<u64> = ids.filter(|id| *id > t.current).collect();
            after.get(n.unsigned_abs() as usize - 1).or(after.last()).copied()
        };
        target.is_some_and(|id| self.goto_state(id))
    }

    /// Make state `id` current. `R` then retraces the way from the old one.
    #[expect(clippy::expect_used, reason = "tree invariant: the current node and its path exist")]
    pub fn goto_state(&mut self, id: u64) -> bool {
        let live = self.snapshot();
        let t = &mut self.state.undo;
        if id == t.current || !t.nodes.contains_key(&id) {
            return false;
        }
        t.nodes.get_mut(&t.current).expect("current kept").snap = Some(Arc::new(live));
        let snap =
            t.nodes.get_mut(&id).and_then(|n| n.snap.take()).expect("other states hold a snapshot");
        let mut child = id;
        while let Some(p) = t.nodes[&child].parent {
            t.nodes.get_mut(&p).expect("on the path").redo = Some(child);
            child = p;
        }
        t.current = id;
        self.restore(Arc::unwrap_or_clone(snap));
        // A file sheet with its rows in memory rebuilds on them: a snapshot
        // may scan a file that `:save` has replaced since.
        let in_memory = matches!(self.origin, Origin::File)
            && self.state.lineage.is_none()
            && self.state.memory_base.is_some();
        if in_memory || matches!(self.origin, Origin::Tail { .. }) || self.state.tail.is_some() {
            // Snapshots predate rows that arrived since; keep the rows, undo the edit.
            if let Err(e) = self.rebuild_plan() {
                debug_assert!(false, "steps applied before: {e}");
            }
        }
        true
    }

    /// Every kept state, oldest first, for `:undotree`.
    pub fn undo_states(&self) -> Vec<UndoState> {
        let t = &self.state.undo;
        let live = self.snapshot();
        let snap = |id: u64| t.nodes[&id].snap.as_deref().unwrap_or(&live);
        t.nodes
            .iter()
            .map(|(&id, n)| UndoState {
                id,
                parent: n.parent,
                depth: t.path(id).len() - 1,
                made_at: n.made_at,
                label: n.parent.map_or("opened".into(), |p| change(snap(p), snap(id))),
                current: id == t.current,
            })
            .collect()
    }
}

impl Sheet {
    /// `:undotree`: one row per state of `of`, oldest first; `change` is
    /// indented by depth, so branches show; `*` marks the current one.
    #[expect(clippy::expect_used, reason = "columns built here have one length")]
    pub fn undo_tree_of(of: &Sheet, id: SheetId) -> Self {
        let states = of.undo_states();
        let now = SystemTime::now();
        let ago = |t: SystemTime| {
            let s = now.duration_since(t).unwrap_or_default().as_secs();
            match s {
                0..60 => format!("{s}s"),
                60..3600 => format!("{}m", s / 60),
                3600..86400 => format!("{}h", s / 3600),
                _ => format!("{}d", s / 86400),
            }
        };
        let df = DataFrame::new_infer_height(vec![
            Column::new("state".into(), states.iter().map(|s| s.id).collect::<Vec<_>>()),
            Column::new("parent".into(), states.iter().map(|s| s.parent).collect::<Vec<_>>()),
            Column::new(
                "current".into(),
                states.iter().map(|s| if s.current { "*" } else { "" }).collect::<Vec<_>>(),
            ),
            Column::new("ago".into(), states.iter().map(|s| ago(s.made_at)).collect::<Vec<_>>()),
            Column::new(
                "change".into(),
                states
                    .iter()
                    .map(|s| format!("{}{}", "  ".repeat(s.depth), s.label))
                    .collect::<Vec<_>>(),
            ),
        ])
        .expect("undo-tree dataframe");
        let origin = Origin::UndoTree { parent: of.id };
        let mut sheet = Sheet::meta(id, format!("{}_undo", of.name), df, origin);
        sheet.view.row_cursor = states.iter().position(|s| s.current).unwrap_or(0);
        sheet
    }
}

/// What turned state `a` into `b`, in a few words.
fn change(a: &Snapshot, b: &Snapshot) -> String {
    if a.steps != b.steps {
        let i = a.steps.iter().zip(&b.steps).take_while(|(x, y)| x == y).count();
        return b.steps.get(i).map_or("edit undone".into(), PlanStep::summary);
    }
    let (a, b) = (&a.view, &b.view);
    let names = |v: &[String]| v.join(", ");
    if a.sort != b.sort {
        let keys: Vec<String> = b
            .sort
            .iter()
            .map(|k| format!("{}{}", if k.order == SortOrder::Desc { "-" } else { "" }, k.column))
            .collect();
        return if keys.is_empty() {
            "clear sort".into()
        } else {
            format!("sort {}", keys.join(", "))
        };
    }
    if a.filter != b.filter || a.filter_expr != b.filter_expr {
        return match (&b.filter_expr, &b.filter) {
            (Some(e), _) => format!("filter {e}"),
            (None, Some(_)) => "filter".into(),
            (None, None) => "clear filter".into(),
        };
    }
    if a.hidden != b.hidden {
        let shown: Vec<String> = b.hidden.difference(&a.hidden).cloned().collect();
        return if shown.is_empty() { "unhide".into() } else { format!("hide {}", names(&shown)) };
    }
    if a.keys != b.keys {
        return format!("keys {}", names(&b.keys));
    }
    if a.type_casts != b.type_casts {
        let new = b.type_casts.iter().find(|c| !a.type_casts.contains(c));
        return new.map_or("type reset".into(), |(c, t)| format!("type {c} {}", t.dtype));
    }
    if a.selected != b.selected {
        return format!("{} selected", b.selected.len());
    }
    if a.frozen_left != b.frozen_left {
        return format!("freeze {}", b.frozen_left);
    }
    "no change".into()
}
