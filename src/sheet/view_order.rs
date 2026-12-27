//! B23: a sorted view's row ids, kept between windows. Without it each
//! window sorted the whole view again, so scrolling a sorted 10M-row view
//! paid a full sort per window.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::*;

/// The sorted view's [`ROW_ID`]s, in view order, and the
/// [`Sheet::scan_stamp`] key they were sorted for. Shared with the window
/// job that fills it. A clone starts empty: another sheet sorts its own rows.
#[derive(Default)]
pub struct ViewOrder(pub(super) Arc<Mutex<Option<(String, Series)>>>);

impl Clone for ViewOrder {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// What a window job of a sorted view needs: built on the UI thread, run
/// in the background.
struct SortedWindow {
    key: String,
    /// The view's row ids in view order: the sort, with no other columns.
    order: LazyFrame,
    /// The view's rows, unsorted, with formats and row ids.
    rows: LazyFrame,
    offset: u64,
    len: u32,
    cache: Arc<Mutex<Option<(String, Series)>>>,
}

impl SortedWindow {
    fn collect(self) -> PolarsResult<DataFrame> {
        let hit = self.cache.lock().ok().and_then(|c| {
            c.as_ref().filter(|(k, _)| *k == self.key).map(|(_, order)| order.clone())
        });
        let order = match hit {
            Some(order) => order,
            None => {
                let df = collect_streaming(self.order)?;
                let order = df.column(ROW_ID)?.as_materialized_series().clone();
                if let Ok(mut c) = self.cache.lock() {
                    *c = Some((self.key, order.clone()));
                }
                order
            }
        };
        let ids: Vec<u64> = order
            .slice(self.offset as i64, self.len as usize)
            .cast(&DataType::UInt64)?
            .u64()?
            .into_no_null_iter()
            .collect();
        // the window's rows, by id, then put in view order
        let df = collect_streaming(self.rows.filter(rid_in(&ids)))?;
        let at: HashMap<u64, IdxSize> = rid_values(&df)?.into_iter().zip(0 as IdxSize..).collect();
        let take: Vec<IdxSize> = ids.iter().filter_map(|r| at.get(r).copied()).collect();
        let take = IdxCa::from_vec("take".into(), take);
        df.take(&take)
    }
}

impl Sheet {
    /// The window load: `window_plan_with_rids`, collected. A sorted view
    /// sorts once per [`Sheet::scan_stamp`] key, then reads each window by
    /// row id. Format columns then see the view's rows unsorted: a rule
    /// that depends on row order may differ from the plain plan's.
    pub fn window_job(&self) -> Box<dyn FnOnce() -> PolarsResult<DataFrame> + Send> {
        let cache = &self.state.view_order.0;
        if self.view.sort.is_empty() {
            // unsorted: free the old order
            if let Ok(mut c) = cache.lock() {
                *c = None;
            }
            let plan = self.window_plan_with_rids();
            return Box::new(move || collect_streaming(plan));
        }
        let load = SortedWindow {
            key: self.scan_stamp().key,
            order: self.sorted_plan(true).select([col(ROW_ID)]),
            rows: self.view_plan_from(self.filtered_plan_with(true, true), true, true, &[]),
            offset: self.view.window_offset,
            len: self.view.window_rows,
            cache: cache.clone(),
        };
        Box::new(move || load.collect())
    }

    /// A copy to read `columns` of the view from, off the screen (S-95). It
    /// shares the row order of a sorted view, and paints nothing.
    pub(crate) fn reader(&self, columns: &[String]) -> Sheet {
        let mut s = self.clone();
        s.state.view_order = ViewOrder(self.state.view_order.0.clone());
        s.view.formats.clear();
        s.view.validations.clear();
        // error rows show in every column
        let unread = (self.all_columns().into_iter())
            .filter(|(n, t)| !columns.contains(n) && !crate::reader::is_error_mark(n, t));
        s.view.hidden.extend(unread.map(|(n, _)| n));
        s
    }

    /// This sheet with `len` rows of the view from `offset` as its window,
    /// or of the selected rows in it. Blocking.
    pub(crate) fn read_window(
        mut self,
        offset: u64,
        len: u32,
        selected: bool,
    ) -> PolarsResult<Sheet> {
        (self.view.window_offset, self.view.window_rows) = (offset, len);
        let rev = self.begin_window();
        let df = if selected {
            let rows = self.view_plan_fmt(true, true, &[]).filter(self.is_selected());
            collect_streaming(rows.slice(offset as i64, len))?
        } else {
            self.window_job()()?
        };
        self.land_window(rev, df);
        Ok(self)
    }

    /// How many of the view's rows are selected: a filter hides some. Blocking.
    pub(crate) fn count_selected(&self) -> PolarsResult<u64> {
        let rows = self.filtered_plan(true).filter(self.is_selected());
        let df = collect_streaming(rows.select([len().alias("n")]))?;
        df.column("n")?.get(0)?.try_extract()
    }
}
