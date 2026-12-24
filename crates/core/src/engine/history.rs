//! The list of texts already read.
use super::*;

impl Engine {
    // ---- backlog --------------------------------------------------------------------------
    /// Entry `i` counted from the newest one: name, text and their heights.
    pub(super) fn history_layout(&self, i: usize) -> Option<(Flow, Flow, i32, i32)> {
        let h = self.history.get(self.history.len().checked_sub(i + 1)?)?;
        let font = self.assets.font(self.state.font_type)?;
        let t = &self.state.text;
        let size = t.size.max(8) as f32;
        let name = layout(&font, &h.name, size, 0, 0, 0);
        let text = layout(&font, &h.text, size, t.w, t.h, t.spacing);
        let (nh, th) = (
            if h.name.is_empty() { 0 } else { name.bottom + 2 },
            text.bottom + 2,
        );
        Some((name, text, nh, th))
    }

    pub(super) fn history_begin(&mut self) {
        let ([_, top, _, bottom], gap) = (self.state.hist_rect, self.state.hist[6]);
        // The furthest position is where the oldest entries fill the view.
        let (mut y, mut last) = (top, 0);
        for i in (0..self.history.len()).rev() {
            y += self.history_layout(i).map_or(0, |l| l.2 + l.3);
            if y >= bottom {
                last = i + 1;
                break;
            }
            y += gap;
        }
        let height = y - top - if last == 0 { gap } else { 0 };
        self.hist_view = Some(HistoryView {
            pos: 0,
            top: last,
            shown: 0,
            height,
            hover: None,
            z: BUTTON_Z + 1 + self.state.priority,
        });
        let shown = self.history_rows().len();
        if let Some(v) = &mut self.hist_view {
            v.shown = shown
        }
    }

    /// Rows currently on screen as (index, y, height). They pile up from the bottom, the newest one first.
    pub(super) fn history_rows(&self) -> Vec<(usize, i32, i32)> {
        let Some(v) = &self.hist_view else { return vec![] };
        let (mut y, mut out) = (self.state.hist_rect[3], vec![]);
        for i in v.pos..self.history.len() {
            let h = self.history_layout(i).map_or(0, |l| l.2 + l.3);
            y -= h;
            if y < self.state.hist_rect[1] {
                break;
            }
            out.push((i, y, h));
            y -= self.state.hist[6];
        }
        out
    }

    /// How many of the newest entries the open list has passed.
    pub fn history_position(&self) -> Option<usize> {
        self.hist_view.as_ref().map(|v| v.pos)
    }

    /// Entry `i` counted from the newest.
    pub(super) fn history_at(&self, i: usize) -> Option<&History> {
        self.history.get(self.history.len().checked_sub(i + 1)?)
    }

    /// Part of a row that holds the text.
    pub(super) fn history_box(&self, (i, y, _): (usize, i32, i32)) -> [i32; 4] {
        let (c, x) = (self.state.hist, self.state.hist_rect[0]);
        let (nh, th) = self.history_layout(i).map_or((0, 0), |l| (l.2, l.3));
        let y = y + if nh > 0 { c[3] } else { 0 };
        [x + c[2], y, self.state.text.size + 2 + self.state.text.w, th]
    }

    pub(super) fn history_input(&mut self) {
        let (mx, my) = self.input.mouse;
        let rows = self.history_rows();
        let hit = rows
            .iter()
            .find(|row| {
                let [x, y, w, h] = self.history_box(**row);
                mx >= x
                    && mx < x + w
                    && my >= y
                    && my < y + h
                    && self.history_at(row.0).is_some_and(|h| !h.voice.is_empty())
            })
            .map(|r| r.0);
        if let Some(view) = &mut self.hist_view {
            (view.hover, view.shown) = (hit, rows.len())
        }
        if self.input.click
            && let Some(i) = hit
        {
            self.input.click = false;
            let v = self.history_at(i).map(|h| h.voice.clone()).unwrap_or_default();
            self.stop(Bus::Voice, -1, 0);
            self.voice_name(0, &v, 0x88, 0);
        }
    }

    pub(super) fn draw_history(&mut self, out: &mut Frame) {
        let Some(v) = self.hist_view.clone() else { return };
        let (c, r) = (self.state.hist, self.state.hist_rect);
        let icon = self.source(self.state.hist_icon);
        for row in self.history_rows() {
            let (i, y, _) = row;
            let Some((name, text, nh, _)) = self.history_layout(i) else {
                continue;
            };
            let entry = self.history_at(i).cloned().unwrap_or_default();
            let on = v.hover == Some(i);
            let mut draws = vec![];
            if on {
                // The entry under the pointer is lit up.
                let [x, y, w, h] = self.history_box(row);
                draws.push(Draw {
                    blend: 2,
                    ..Draw::image(Source::Solid(w as u32, h as u32, 0xff4e_4e4e), x as f32, y as f32)
                });
            }
            if nh > 0
                && !entry.voice.is_empty()
                && let Some(src) = icon.clone()
            {
                draws.push(Draw::image(src, (r[0] + c[4]) as f32, (y + c[5]) as f32))
            }
            out.draw(&self.assets, &mut self.cache, &draws);
            let tint = if on { c[8] } else { c[7] } as u32 | 0xff00_0000;
            let ink = self.ink();
            let (fg, edge) = self.speaker_colors(&entry.name).unwrap_or((ink.fg, ink.edge));
            let ink = Ink {
                fg: multiply(fg, tint),
                edge: multiply(edge | 0xff00_0000, tint),
                ..ink
            };
            self.draw_flow(&name, (r[0] + c[0], y + c[1]), ink, out);
            let at = y + if nh > 0 { c[3] } else { 0 };
            self.draw_flow(&text, (r[0] + c[2], at), ink, out);
        }
    }
}
