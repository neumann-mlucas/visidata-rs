//! Drawing the screen: title bar, sheet, status line, sidebar, panes, which-key popup, pivot preview.

use super::*;
use crate::plugins::Bar;

impl App {
    pub(super) fn draw<B: ratatui::backend::Backend>(
        &mut self,
        term: &mut Terminal<B>,
    ) -> Result<()>
    where
        B::Error: Send + Sync + 'static,
    {
        self.note_toast();
        let s = self.sheets.active();
        let working = !s.is_loaded() || s.is_counting() || !self.busy.is_empty();
        self.working_since = working.then(|| self.working_since.unwrap_or_else(Instant::now));
        self.drawn_spin = self.spin();
        self.refresh_sidebar_stats();
        // A `vd.statusline` that just failed: draw again with the built-in
        // bar and the reason on it.
        for _ in 0..2 {
            term.draw(|f| {
                self.render(f);
                crate::theme::downgrade(f.buffer_mut(), self.color, &self.theme);
            })?;
            match self.plugins.as_ref().and_then(|p| p.take_bar_error()) {
                Some(e) => self.fail(e),
                None => break,
            }
        }
        self.published.due = true;
        self.publish_state();
        Ok(())
    }

    /// Spinner frame once background work has lasted long enough to mention.
    pub(super) fn spin(&self) -> Option<usize> {
        let ms = self.working_since?.elapsed().as_millis();
        (ms >= SPIN_AFTER_MS).then_some((ms / 100) as usize % SPINNER.len())
    }

    /// `&mut` only to clamp the view to the sheet area measured here.
    pub(super) fn render(&mut self, f: &mut ratatui::Frame<'_>) {
        let area = f.area();
        // the scheme's screen colours under everything drawn later; widgets
        // that set no colour of their own keep them
        let base = crate::style::Style::default().fg(self.theme.fg).bg(self.theme.bg);
        f.buffer_mut().set_style(area, ratatui::style::Style::from(base));
        // `vd.titlebar(false)` (S-59): no top row, except a split's pane titles
        let titled =
            self.split.is_some() || !self.plugins.as_ref().is_some_and(|p| p.title_hidden());
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(u16::from(titled)),
                Constraint::Min(0),
                Constraint::Length(1),
            ])
            .split(area);
        let main_area = chunks[1];
        let preview = self.prompt.input.is_some().then_some(()).and(self.command_preview.as_ref());
        let explained = preview.is_some();
        let (sheet_area, plan_area) = if self.sidebar.is_none() && preview.is_none() {
            (main_area, None)
        } else {
            let halves = Layout::default()
                .direction(Direction::Horizontal)
                .constraints(if preview.is_some() {
                    [Constraint::Percentage(50), Constraint::Percentage(50)]
                } else {
                    [Constraint::Percentage(65), Constraint::Percentage(35)]
                })
                .split(main_area);
            (halves[0], Some(halves[1]))
        };
        // `Z` (S-23 B): two panes, each a title row over its table; the
        // focused one shows the active sheet.
        if self.split.as_ref().is_some_and(|sp| self.sheets.find_by_id(sp.other).is_none()) {
            self.split = None; // its sheet was closed
        }
        let (title_area, sheet_area, other) = match &self.split {
            None => (chunks[0], sheet_area, None),
            Some(sp) => {
                let region = Rect { y: chunks[0].y, height: sheet_area.height + 1, ..sheet_area };
                let halves = Layout::default()
                    .direction(match sp.vertical {
                        true => Direction::Horizontal,
                        false => Direction::Vertical,
                    })
                    .constraints({
                        // `disp_splitwin_pct` (S-65 §3.2): the second pane's share
                        let second = match self.theme.splitwin_pct {
                            0 => 50,
                            p => p.clamp(1, 99),
                        };
                        [Constraint::Percentage(100 - second), Constraint::Percentage(second)]
                    })
                    .split(region);
                let (mine, theirs) = match sp.focus_first {
                    true => (halves[0], halves[1]),
                    false => (halves[1], halves[0]),
                };
                let rows = |r: Rect| {
                    let t = Rect { height: 1, ..r };
                    let b = Rect { y: r.y + 1, height: r.height.saturating_sub(1), ..r };
                    (t, b)
                };
                let (t, b) = rows(mine);
                (t, b, Some((rows(theirs), sp.other)))
            }
        };
        // the footer (S-36 C): the table's last rows, one per aggregator,
        // leaving the header and a row above them
        let rows = match self.footer_key() {
            Some(_) => self.sheets.active().footer_height() as u16,
            None => 0,
        }
        .min(sheet_area.height.saturating_sub(2));
        let (sheet_area, footer_area) = match rows {
            0 => (sheet_area, None),
            n => (
                Rect { height: sheet_area.height - n, ..sheet_area },
                Some(Rect { y: sheet_area.y + sheet_area.height - n, height: n, ..sheet_area }),
            ),
        };
        let head = crate::widget::header_rows(&self.theme);
        let data_rows = (sheet_area.height as usize).saturating_sub(head.into()).max(1);
        self.viewport_rows = crate::widget::body_rows(
            &self.sheets.active().view,
            self.theme.multiline_focus,
            data_rows,
        );
        // the preview panel (S-86) is gone after the command: scrolling and a
        // chart the command makes size themselves to the area without it
        self.viewport_cols = match (preview, plan_area) {
            (Some(_), Some(panel)) => sheet_area.width + panel.width,
            _ => sheet_area.width,
        };
        self.sheet_area = sheet_area;
        // ponytail: the notes file is read here on first sight, on the UI
        // thread; it's small. Move to a job if notes files grow.
        let _ = self.notes_mut();
        let lua_render = self.plugins.as_ref().filter(|p| p.has_renderers());
        let render_cell =
            |c: &str, d: &DataType, v: &AnyValue| lua_render.and_then(|p| p.render(c, d, v));
        let render = lua_render.map(|_| &render_cell as crate::widget::CellRenderer);
        // the preview panel (S-86) doesn't scroll the table: it closes with
        // the ex line, and the table keeps its columns in view
        let clamp_area = Rect { width: self.viewport_cols, ..sheet_area };
        let s = self.sheets.active_mut();
        refresh_widths(s, render, &self.theme);
        // A stale window may be shorter than the view being loaded (rows
        // just added): clamping to it would lose the cursor.
        if let Some(df) = s.window().filter(|_| s.is_loaded()).cloned() {
            clamp_view(&mut s.view, &df, clamp_area, head, &s.state.widths, &self.theme);
        }

        if let Some(((title, table), id)) = other
            && let Some(s) = self.sheets.find_by_id_mut(id)
        {
            refresh_widths(s, render, &self.theme);
            if let Some(df) = s.window().filter(|_| s.is_loaded()).cloned() {
                clamp_view(&mut s.view, &df, table, head, &s.state.widths, &self.theme);
            }
            let Some(s) = self.sheets.find_by_id(id) else {
                return;
            };
            self.render_titlebar(f, title, s, 2);
            self.draw_sheet(f, table, s, render, None);
            // the unfocused pane is dim
            f.buffer_mut().set_style(
                Rect { height: table.height + 1, ..title },
                Style::default().add_modifier(Modifier::DIM),
            );
        }
        if titled {
            self.render_titlebar(f, title_area, self.sheets.active(), 1);
        }
        let s = self.sheets.active();
        let notes =
            self.notes_path().and_then(|p| self.notes.get(&p)).filter(|n| !n.notes.is_empty());
        // a row's key text once per frame, not once per cell
        let keys_of = std::cell::RefCell::new(std::collections::HashMap::new());
        let noted = |ri: usize, column: &str| {
            notes.is_some_and(|n| {
                let rid = s.window_rids().get(ri).copied();
                let mut cache = keys_of.borrow_mut();
                let keys = cache.entry(ri).or_insert_with(|| {
                    s.window()
                        .filter(|_| !s.view.keys.is_empty())
                        .map(|df| crate::sheet::key_text(df, &s.view.keys, ri))
                });
                n.get(rid, keys.as_deref(), column).is_some()
            })
        };
        let noted = notes.map(|_| &noted as crate::widget::Noted);
        self.draw_sheet(f, sheet_area, s, render, noted);
        if let (Some(area), Some(df)) = (footer_area, s.window()) {
            // last totals while new ones are on their way, dim
            let fresh = self.current_footer();
            let mine = format!("{}|", s.id);
            let stale = self.footer.latest().filter(|(k, _)| k.starts_with(&mine));
            let shown = fresh.or(stale.map(|(_, f)| f));
            let rows = shown.map_or(&[][..], |t| t.as_slice());
            crate::widget::paint_footer(
                f.buffer_mut(),
                area,
                &s.view,
                df,
                &s.state.widths,
                &self.theme,
                rows,
            );
            if fresh.is_none() {
                f.buffer_mut().set_style(area, Style::default().add_modifier(Modifier::DIM));
            }
        }
        // Rows from the old window, while a slow new one is on its way.
        let s = self.sheets.active();
        if !s.is_loaded() && self.spin().is_some() {
            f.buffer_mut().set_style(sheet_area, Style::default().add_modifier(Modifier::DIM));
        }
        if let Some(area) = plan_area {
            match self.command_preview.as_ref().filter(|_| self.prompt.input.is_some()) {
                Some(p) => self.render_command_preview(f, area, p),
                None => self.render_sidebar(f, area),
            }
        }

        self.render_statusbar(f, chunks[2]);
        if let (Some(m), Some((prompt, line))) = (&self.prompt.completion, &self.prompt.input) {
            let x = prompt.label().width() + line.text()[..m.start].width();
            // the list of commands stays clear of the panel that explains one
            let width = match explained && m.start == 0 {
                true => sheet_area.width,
                false => area.width,
            };
            self.render_completion(f, Rect { height: chunks[2].y, width, ..area }, x as u16, m);
        }
        self.pending.pages = match self.which_key_due() {
            true => self.render_which_key(f, main_area),
            false => 0,
        };
    }

    /// A prefix is pending and `which_key_delay` has passed.
    fn which_key_due(&self) -> bool {
        let delay = Duration::from_millis(self.theme.which_key_delay);
        self.pending.popup_due(delay)
    }

    /// The popup is due but not drawn yet: the loop's tick draws it.
    pub(super) fn which_key_due_now(&self) -> bool {
        self.which_key_due() && self.pending.pages == 0
    }

    /// A sheet's body: a table, or a chart for plot and bar sheets (S-23 C).
    fn draw_sheet(
        &self,
        f: &mut ratatui::Frame<'_>,
        area: Rect,
        sheet: &Sheet,
        render: Option<crate::widget::CellRenderer>,
        noted: Option<crate::widget::Noted>,
    ) {
        let theme = &self.theme;
        match sheet.origin {
            Origin::Plot { .. } => {
                f.render_widget(crate::widget::PlotWidget { sheet, theme }, area)
            }
            Origin::Bars { .. } => {
                f.render_widget(crate::widget::BarsWidget { sheet, theme }, area)
            }
            _ => f.render_widget(
                SheetWidget {
                    sheet,
                    theme,
                    render,
                    noted,
                    no_color: self.color == crate::theme::ColorDepth::None,
                    visual: self.visual_on(sheet),
                },
                area,
            ),
        }
    }

    /// The preview panel (S-86): the result on the sample, drawn as its
    /// sheet draws it, or the command's help under any error.
    pub(super) fn render_command_preview(
        &self,
        f: &mut ratatui::Frame<'_>,
        area: Rect,
        p: &super::command_preview::CommandPreview,
    ) {
        use super::command_preview::PREVIEW_ROWS;
        let inner = area.inner(ratatui::layout::Margin { horizontal: 1, vertical: 1 });
        // a bar chart that doesn't fit says how many bars show
        let sheet = p.body.as_ref().and_then(|b| b.as_ref().ok());
        let error = p.body.as_ref().and_then(|b| b.as_ref().err());
        let bars = sheet.and_then(|s| crate::widget::bars_fit(s, inner)).filter(|b| b.fit < b.n);
        let bars = bars.map_or(String::new(), |b| format!(", {} of {} bars", b.fit, b.n));
        let title = match sheet {
            Some(_) => {
                format!(" {} preview: first {PREVIEW_ROWS} rows{bars} (Enter = all) ", p.cmd)
            }
            None => format!(" {} ", p.cmd),
        };
        let block = ratatui::widgets::Block::default()
            .title(title)
            .borders(ratatui::widgets::Borders::ALL)
            .style(Style::default().fg(self.theme.header_fg));
        let inner = block.inner(area);
        f.render_widget(block, area);
        match sheet {
            Some(sheet) => self.draw_sheet(f, inner, sheet, None, None),
            None => {
                let size = (inner.width, inner.height);
                let lines = p.help.lines(error.map(String::as_str), size, &self.theme);
                f.render_widget(Paragraph::new(lines), inner);
            }
        }
    }

    pub(super) fn render_sidebar(&self, f: &mut ratatui::Frame<'_>, area: Rect) {
        use ratatui::text::Text;
        let Some(page) = &self.sidebar else { return };
        let s = self.sheets.active();
        let column = self.current_column_name().unwrap_or_default();
        let err = |e: PolarsError| format!("<error>: {e}");
        let bold: ratatui::style::Style = Style::default().add_modifier(Modifier::BOLD).into();
        let cell = || match s.cursor_value(&column) {
            Some(v) if !v.is_null() => crate::sheet::any_text(&v),
            Some(_) => "null".into(),
            None => String::new(),
        };
        // a page about a column starts with its name
        let about = |body: Text<'static>| {
            let mut text = Text::styled(column.clone(), bold);
            text.extend(body.lines);
            text
        };
        let text: Text<'static> = match page {
            SidebarPage::Plan => s.window_plan().describe_plan().unwrap_or_else(err).into(),
            SidebarPage::PlanOpt => {
                s.window_plan().describe_optimized_plan().unwrap_or_else(err).into()
            }
            SidebarPage::Column => about(match &self.sidebar_stats {
                None => Text::default(),
                Some((_, Err(e))) => e.clone().into(),
                Some((_, Ok(page))) => {
                    page.lines(usize::from(area.width.saturating_sub(2)), &self.theme).into()
                }
            }),
            SidebarPage::Lua(name) => {
                let lines = self.plugins.as_ref().map(|p| {
                    p.page(name, &self.bar_ctx(s, 1, area.width), &cell())
                        .unwrap_or_else(|e| vec![Line::from(e)])
                });
                lines.unwrap_or_default().into()
            }
            SidebarPage::Cell => {
                let mut text = about(cell().into());
                if let Some(n) = self.cursor_note() {
                    text.extend([Line::default(), Line::styled("note", bold)]);
                    text.extend(Text::from(n.text.clone()).lines);
                }
                text
            }
            SidebarPage::Help => {
                let line = |c: &Chord| {
                    let keys: Vec<String> = c.on.iter().map(|k| k.to_string()).collect();
                    Line::from(vec![
                        Span::styled(format!("{:>7}", keys.join(" ")), bold),
                        Span::raw(format!("  {}", crate::keymap::label(&c.desc))),
                    ])
                };
                self.keymap.chords(Layer::Sheet).iter().map(line).collect::<Vec<_>>().into()
            }
        };
        let (title, next) = self.sidebar_title(page, usize::from(area.width.saturating_sub(2)));
        let block = ratatui::widgets::Block::default()
            .title(title)
            .title(next.right_aligned())
            .borders(ratatui::widgets::Borders::ALL)
            .border_style(Style::default().fg(self.theme.plan_border_fg));
        let p = Paragraph::new(text)
            .style(Style::default().fg(self.theme.overlay_fg))
            .block(block)
            .wrap(ratatui::widgets::Wrap { trim: false });
        f.render_widget(p, area);
    }

    /// The sidebar's border texts in `width` cells (S-114): the pages, `page`
    /// in bold, and the key that shows the next one. A narrow sidebar names
    /// `page` alone.
    fn sidebar_title(&self, page: &SidebarPage, width: usize) -> (Line<'static>, Line<'static>) {
        let chords = self.keymap.chords(Layer::Sheet);
        let key = chords.iter().find(|c| c.run == [Action::CycleSidebar]);
        let key = key.map_or(String::new(), |c| format!(" {} ", super::hints::keys_text(&c.on)));
        let current = match page {
            SidebarPage::PlanOpt => "plan (opt)",
            page => page.name(),
        };
        let lua = self.plugins.as_ref().map(|p| p.page_names()).unwrap_or_default();
        let pages = ["column", "cell", "help", "plan"].map(String::from).into_iter().chain(lua);
        let here = match page {
            SidebarPage::PlanOpt => "plan",
            page => page.name(),
        };
        let bold = Style::default().add_modifier(Modifier::BOLD);
        let mut all = vec![Span::raw(" ")];
        for (i, name) in pages.enumerate() {
            if i > 0 {
                all.push(Span::raw("·"));
            }
            all.push(match name == here {
                true => Span::styled(current.to_string(), bold),
                false => Span::raw(name),
            });
        }
        all.push(Span::raw(" "));
        let all = Line::from(all);
        let room = width.saturating_sub(key.width());
        let title = match all.width() <= room {
            true => all,
            false => Line::styled(format!(" {current} "), bold),
        };
        let key = if title.width() <= room { key } else { String::new() };
        (title, Line::raw(key))
    }

    /// The which-key popup (S-63): the next keys grouped by VisiData's menu,
    /// in columns, a page at a time. Returns the page count.
    pub(super) fn render_which_key(&self, f: &mut ratatui::Frame<'_>, area: Rect) -> usize {
        use super::hints::{Cell, column_width, columns, fit_height, prefix_meaning, rows};
        // S-64: the leader tree's rows when the option is on
        let leader = self.option_value("leader") == "true";
        let chords = leader.then(|| self.keymap.chords(crate::keymap::Layer::Sheet));
        let rows = rows(&self.pending.candidates, &self.pending.keys, chords);
        let cw = column_width(&rows);
        let per_page = ((area.width as usize).saturating_sub(2) / cw).max(1);
        // two thirds of the sheet area, borders included
        let max_h = (area.height as usize * 2 / 3).max(4).saturating_sub(2);
        let h = fit_height(&rows, per_page, max_h);
        let cols = columns(&rows, h);
        let pages = cols.len().div_ceil(per_page).max(1);
        let page = self.pending.page.min(pages - 1);
        let shown = &cols[(page * per_page).min(cols.len())..cols.len().min((page + 1) * per_page)];
        let key_w = rows.iter().map(|r| r.key.width()).max().unwrap_or(1).max(3);
        let key_style = Style::default().fg(self.theme.which_key_fg).add_modifier(Modifier::BOLD);
        let header_style = Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
        let lines: Vec<Line> = (0..h)
            .map(|y| {
                let mut spans = Vec::new();
                for col in shown {
                    let mut cell = match col.get(y) {
                        Some(Cell::Header(g)) => vec![Span::styled(format!(" {g}"), header_style)],
                        Some(Cell::Entry(r)) => {
                            let room = cw.saturating_sub(key_w + 3);
                            let desc = super::hints::at_most(&r.desc, room);
                            vec![
                                Span::styled(format!(" {:>key_w$} ", r.key), key_style),
                                Span::raw(desc),
                            ]
                        }
                        None => vec![],
                    };
                    let used: usize = cell.iter().map(Span::width).sum();
                    cell.push(Span::raw(" ".repeat(cw.saturating_sub(used))));
                    spans.extend(cell);
                }
                Line::from(spans)
            })
            .collect();
        let w = (shown.len() * cw + 2).min(area.width as usize) as u16;
        let h = (h as u16 + 2).min(area.height);
        let x = area.x + area.width.saturating_sub(w);
        let y = area.y + area.height.saturating_sub(h);
        let rect = Rect { x, y, width: w, height: h };
        let typed = self.pending.text("");
        let title = match prefix_meaning(&self.pending.keys, leader) {
            Some(m) => format!(" {typed} = {m} "),
            None => format!(" {typed} "),
        };
        let mut block = ratatui::widgets::Block::default()
            .title(title)
            .borders(ratatui::widgets::Borders::ALL)
            .style(Style::default().bg(self.theme.overlay_bg).fg(self.theme.overlay_fg));
        if pages > 1 {
            block = block.title_bottom(
                Line::from(format!(" page {}/{pages} · PgDn PgUp ", page + 1)).right_aligned(),
            );
        }
        f.render_widget(ratatui::widgets::Clear, rect);
        f.render_widget(Paragraph::new(lines).block(block), rect);
        pages
    }

    /// The Tab completion menu (S-63 §5): above the status line, at the
    /// completed word, ten rows around the chosen one.
    fn render_completion(
        &self,
        f: &mut ratatui::Frame<'_>,
        above: Rect,
        x: u16,
        m: &super::complete::Menu,
    ) {
        const ROWS: usize = 10;
        let first = m.at.map_or(0, |i| i.saturating_sub(ROWS - 1));
        let shown = &m.items[first..m.items.len().min(first + ROWS)];
        let text_w = shown.iter().map(|c| c.text.width()).max().unwrap_or(0);
        let note_w = shown.iter().map(|c| c.note.width()).max().unwrap_or(0).min(40);
        let note_w = note_w.min((above.width as usize).saturating_sub(text_w + 4));
        let title_w = m.title.as_ref().map_or(0, |t| t.width() + 2);
        let w = (text_w + note_w + 4).max(title_w).min(above.width as usize) as u16;
        let h = (shown.len() as u16 + u16::from(m.title.is_some())).min(above.height);
        let x = x.min(above.width.saturating_sub(w));
        let rect = Rect { x: above.x + x, y: above.y + above.height - h, width: w, height: h };
        let title = m.title.iter().map(|t| {
            Line::from(Span::styled(format!(" {t}"), Style::default().add_modifier(Modifier::DIM)))
        });
        let lines: Vec<Line> = title
            .chain(shown.iter().enumerate().map(|(i, c)| {
                let on = m.at == Some(first + i);
                let style = match on {
                    true => Style::default().add_modifier(Modifier::REVERSED),
                    false => Style::default(),
                };
                Line::from(vec![
                    Span::styled(format!(" {:<text_w$} ", c.text), style),
                    Span::styled(
                        format!("{} ", super::hints::at_most(&c.note, note_w)),
                        Style::default().add_modifier(Modifier::DIM),
                    ),
                ])
            }))
            .collect();
        let style = Style::default().bg(self.theme.overlay_bg).fg(self.theme.overlay_fg);
        f.render_widget(ratatui::widgets::Clear, rect);
        f.render_widget(Paragraph::new(lines).style(style), rect);
    }

    /// `crumbs | what shapes the view …| column | row`. The position on the
    /// right always shows; the crumbs give up their head, the chips their tail.
    pub(super) fn render_titlebar(
        &self,
        f: &mut ratatui::Frame<'_>,
        area: Rect,
        s: &Sheet,
        pane: u8,
    ) {
        let line = match self.lua_bar(Bar::Title, s, pane, area.width) {
            Some(line) => line,
            None => {
                let (left, right) = self.title_segments(s, area.width);
                crate::plugins::compose(left, right, area.width)
            }
        };
        f.render_widget(Paragraph::new(line).style(self.theme.titlebar_mid()), area);
    }

    /// The built-in title bar of `s`, `width` cells wide: crumbs and chips
    /// left, column and row right.
    pub(super) fn title_segments(&self, s: &Sheet, width: u16) -> crate::plugins::Segments {
        let View { row_cursor, col_cursor, window_offset, .. } = s.view;
        let (rows, cols) = s.window().map(|df| (df.height(), df.width())).unwrap_or((0, 0));
        let abs_row = window_offset + row_cursor as u64 + u64::from(rows > 0); // 1-based
        let col = col_cursor + usize::from(cols > 0); // 1-based
        let total = s.row_count().map_or_else(|| "?".to_string(), grouped);
        let position = format!(" row {}/{total} ", grouped(abs_row));
        let col_name = s
            .window()
            .and_then(|df| df.get_column_names().get(col_cursor).map(|n| n.to_string()))
            .unwrap_or_default();
        let column = format!(" {} {col}/{cols} ", truncate_head(&col_name, 24));

        let mut chips: Vec<String> =
            self.spin().map(|i| SPINNER[i].to_string()).into_iter().collect();
        if let Some(fl) = &s.view.filter {
            chips.push(format!("filter {}~{}", fl.column, fl.regex));
        }
        if let Some(p) = &s.view.filter_expr {
            chips.push(format!("filter {p}"));
        }
        // One key shows as the header's arrow.
        if s.view.sort.len() > 1 {
            let keys: Vec<String> = s
                .view
                .sort
                .iter()
                .map(|k| {
                    let arrow = if k.order == SortOrder::Asc { '▲' } else { '▼' };
                    format!("{}{arrow}", k.column)
                })
                .collect();
            chips.push(format!("sort {}", keys.join(" ")));
        }
        if !s.view.selected.is_empty() {
            chips.push(format!("sel {}", grouped(s.view.selected.len() as u64)));
        }
        if !s.view.hidden.is_empty() {
            chips.push(format!("hidden {}", s.view.hidden.len()));
        }
        if s.state.linked {
            let behind = self.busy.iter().any(|j| j.label == "refresh" && j.sheet_id == s.id);
            chips.push(if behind { "⟳!" } else { "⟳" }.into());
        }
        let chips = match chips.is_empty() {
            true => String::new(),
            false => format!(" {} ", chips.join(" · ")),
        };

        let room = (width as usize).saturating_sub(position.width() + column.width());
        // Chips get at most a third of the room from a long name.
        let name_room = room.saturating_sub(chips.width().min(room / 3) + 2);
        let name = format!(" {} ", truncate_head(&crumbs(&self.sheets, s), name_room));
        let chips: String =
            crate::widget::take_width(chips.chars(), room.saturating_sub(name.width())).collect();
        let th = &self.theme;
        let left =
            vec![Span::styled(name, th.titlebar_left()), Span::styled(chips, th.titlebar_mid())];
        let right = vec![
            Span::styled(column, th.titlebar_mid().add_modifier(Modifier::BOLD)),
            Span::styled(position, th.titlebar_right()),
        ];
        (left, right)
    }

    /// The bar a `vd.statusline` / `vd.titlebar` function draws, if any.
    fn lua_bar(&self, bar: Bar, s: &Sheet, pane: u8, width: u16) -> Option<Line<'static>> {
        let p = self.plugins.as_ref().filter(|p| p.has_bar(bar))?;
        let mut ctx = self.bar_ctx(s, pane, width);
        if bar == Bar::Status {
            // The title fits the room the status line's right side leaves.
            let right: usize = ctx.status.1.iter().map(Span::width).sum();
            ctx.title = self.title_segments(s, width.saturating_sub(right as u16));
        }
        let (left, right) = p.bar(bar, &ctx)?;
        Some(crate::plugins::compose(left, right, width))
    }

    pub(super) fn render_statusbar(&self, f: &mut ratatui::Frame<'_>, area: Rect) {
        // Prompts and messages own the line; a `vd.statusline` draws the rest.
        let owned = self.prompt.input.is_some() || self.confirm.is_some() || self.toast.is_some();
        let rec = self.recording.is_some() && self.prompt.input.is_none();
        let rec =
            rec.then(|| Span::styled("● rec ", self.theme.toast().add_modifier(Modifier::BOLD)));
        // a replay, a script or a macro: the steps to run (`<C-k>` drops
        // them); a prompt or a question keeps the line for its own text
        let asks = self.prompt.input.is_some() || self.confirm.is_some();
        let left = if asks { 0 } else { self.macro_queue.len() };
        let rec = rec
            .or_else(|| (left > 0).then(|| Span::styled(format!("▶ {left} "), self.theme.toast())));
        let width = area.width.saturating_sub(rec.as_ref().map_or(0, |r| r.width() as u16));
        let lua =
            (!owned).then(|| self.lua_bar(Bar::Status, self.sheets.active(), 1, width)).flatten();
        let mut text = lua.unwrap_or_else(|| {
            let (mut left, right) = self.status_segments();
            if self.prompt.input.is_some() {
                scroll_prompt(&mut left, &right, width);
            }
            crate::plugins::compose(left, right, width)
        });
        if let Some(rec) = rec {
            text.spans.insert(0, rec);
        }
        f.render_widget(Paragraph::new(text).style(self.theme.statusbar()), area);
    }

    /// The built-in status line: a prompt, message or stats left, the last
    /// command right.
    pub(super) fn status_segments(&self) -> crate::plugins::Segments {
        let text = match (
            &self.prompt.input,
            self.confirm.as_ref().map(|(_, q)| q).or(self.toast.as_ref()),
            self.pending.count,
            !self.pending.keys.is_empty(),
        ) {
            (Some((prompt, line)), _, _, _) => {
                // Cursor = reversed cell (a space at the end of the line).
                let (before, after) = line.split();
                let mut rest = after.chars();
                let at = rest.next().map_or(" ".to_string(), String::from);
                Line::from(vec![
                    Span::styled(prompt.label(), Style::default().fg(self.theme.which_key_fg)),
                    Span::raw(before.to_string()),
                    Span::styled(at, Style::default().add_modifier(Modifier::REVERSED)),
                    Span::raw(rest.as_str().to_string()),
                    Span::styled(
                        if line.is_normal() { "  -- NORMAL --" } else { "" },
                        Style::default().fg(self.theme.which_key_fg),
                    ),
                    // a prompt's message, else its preview (S-63 §6), after the
                    // text; while the text is empty, what the prompt takes (S-66)
                    Span::styled(
                        match (&self.toast, &self.prompt.preview) {
                            (Some(t), _) => format!("   {t}"),
                            (None, _) if line.text().is_empty() => {
                                format!("   {}", prompt.spec().help)
                            }
                            (None, p) => p
                                .as_ref()
                                .and_then(|p| p.shown())
                                .map_or(String::new(), |n| format!("   {n}")),
                        },
                        Style::default().add_modifier(Modifier::DIM),
                    ),
                ])
            }
            // Polars errors span lines (plan dumps); the bar shows the first.
            (_, Some(t), _, _) => Line::from(Span::styled(
                t.lines().next().unwrap_or_default().to_string(),
                self.theme.toast(),
            )),
            (_, _, Some(c), _) => Line::from(format!("count: {c}")),
            _ if !self.busy.is_empty() => Line::from(format!(
                "working: {}…",
                self.busy.iter().map(|j| j.label).collect::<Vec<_>>().join(", ")
            )),
            (_, _, _, true) => Line::from(format!("pending: {}", self.pending.text(" "))),
            _ if let Some(v) = self
                .live_visual()
                .or(self.vim.visual.filter(|v| v.sheet != self.sheets.active().id)) =>
            {
                let (a, b) = v.rows();
                let what = if v.block { "block" } else { "rows" };
                Line::from(format!(
                    " -- VISUAL -- {what} {}–{} · s u select · y copy · d delete · e set · \" sheet · : ex · Esc",
                    a + 1,
                    b + 1
                ))
            }
            _ if let Some(line) = self.bars_status() => Line::from(line),
            _ if self.sheets.active().state.plot.is_some() => {
                let s = self.sheets.active();
                let [x0, y0, w, h] = s.state.plot.as_ref().map_or([0.0; 4], |v| v.cursor);
                // x as on its axis: a date reads as a date
                let dtype = match (&s.origin, s.window()) {
                    (Origin::Plot { x, .. }, Some(df)) => df.column(x).ok().map(|c| c.dtype()),
                    _ => None,
                };
                let dtype = dtype.unwrap_or(&polars::prelude::DataType::Float64);
                let at = |v: f64| crate::sheet::axis_text(v, dtype, w);
                let n = |v: f64| crate::sheet::axis_num(v, h);
                Line::from(format!(
                    " box x {}–{} · y {}–{} · hjkl move · HJKL size · + - zoom · _ fit · s u select · Enter rows",
                    at(x0),
                    at(x0 + w),
                    n(y0),
                    n(y0 + h)
                ))
            }
            _ => match self.current_sel_stats() {
                Some(stats) => Line::from(
                    stats.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(" · "),
                ),
                None => match self.hint_line() {
                    Some(h) => Line::from(Span::styled(
                        format!(" {h}"),
                        Style::default().add_modifier(Modifier::DIM),
                    )),
                    None => Line::default(),
                },
            },
        };
        // VisiData's right side: the last command's keys and name.
        let right = match self.prompt.input.is_some() || self.confirm.is_some() {
            true => vec![],
            false => vec![Span::styled(
                format!(" {} ", self.last_cmd),
                self.theme.statusbar().add_modifier(Modifier::DIM),
            )],
        };
        (text.spans, right)
    }
}

/// `sales.csv › freq(region) › region=north`: the stack up to `s`, each
/// name without the `: parent` its command appended. A file shows by its
/// file name, and a part of a file the stack already names by the part
/// alone: `book.xlsx: sheets › Sheet2`.
fn crumbs(sheets: &crate::sheet::Sheets, s: &Sheet) -> String {
    let mut names: Vec<String> = Vec::new();
    for (i, sh) in sheets.iter().enumerate() {
        let short = sh
            .origin
            .parent()
            .and_then(|id| sheets.find_by_id(id))
            .and_then(|p| sh.name.strip_suffix(p.name.as_str())?.strip_suffix(": "))
            .unwrap_or(&sh.name);
        let file = sh.source.path.as_deref().and_then(|p| {
            let rest = short.strip_prefix(p.to_string_lossy().as_ref())?;
            Some((p.file_name()?.to_string_lossy().into_owned(), rest))
        });
        let named = |path| sheets.iter().take(i).any(|o| o.source.path.as_deref() == Some(path));
        let short = match (file, sh.source.path.as_deref()) {
            (Some((_, rest)), Some(path)) if rest.starts_with(':') && named(path) => {
                rest[1..].to_string()
            }
            (Some((base, rest)), _) => format!("{base}{rest}"),
            _ => short.to_string(),
        };
        names.push(short);
        if sh.id == s.id {
            break;
        }
    }
    names.join(" › ")
}

/// Drop the start of a prompt's text that pushes its cursor off a line of
/// `width` cells: `left` is the label, the text before the cursor, the cursor.
fn scroll_prompt(left: &mut [Span<'static>], right: &[Span<'static>], width: u16) {
    let [label, before, cursor, ..] = left else { return };
    let taken: usize = right.iter().map(Span::width).sum::<usize>() + label.width();
    let room = (width as usize).saturating_sub(taken + cursor.width());
    if before.width() > room {
        let kept = before.content.chars().rev();
        let kept = crate::widget::take_width(kept, room.saturating_sub(1)).collect::<Vec<_>>();
        before.content =
            std::iter::once('…').chain(kept.into_iter().rev()).collect::<String>().into();
    }
}
