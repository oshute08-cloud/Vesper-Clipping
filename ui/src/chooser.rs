//! Picks several clips for Studio, in the order they are clicked.
use super::*;

pub struct Chooser {
    picked: Vec<PathBuf>,
    /// How many more pieces the timeline can hold.
    most: usize,
    scroll: f32,
}
pub enum Verdict {
    Waiting,
    Cancelled,
    Chosen(Vec<PathBuf>),
}
impl Chooser {
    pub fn new(most: usize) -> Self {
        Self {
            picked: vec![],
            most,
            scroll: 0.,
        }
    }
    /// Choose a clip, or let go of it again. The others close the gap.
    pub fn press(&mut self, path: &Path) {
        if let Some(i) = self.picked.iter().position(|p| p == path) {
            self.picked.remove(i);
        } else if self.picked.len() < self.most {
            self.picked.push(path.into());
        }
    }
    fn place(&self, path: &Path) -> Option<usize> {
        self.picked.iter().position(|p| p == path)
    }
}
impl Library {
    /// Some clips already chosen, for review renders.
    pub fn pose_choice(&self, chooser: &mut Chooser) {
        for i in [2, 0, 5] {
            if let Some(clip) = self.clips.get(i) {
                chooser.press(&clip.path);
            }
        }
    }
    pub fn choose_clips(&mut self, ui: &mut Ui, chooser: &mut Chooser, blocked: bool) -> Verdict {
        let (dx, dy) = extra(ui);
        self.tick(ui.ctx());
        let area = rect(24., 86., 1352. + dx, 694. + dy);
        panel(ui, area);
        text(ui, 52., 124., "Add clips", 28., WHITE);
        let hint = "Click them in the order they should play, or drop files from a folder.";
        text(ui, 52., 158., hint, 17., MUTED);
        let edge = area.right() - 28.;
        let count = chooser.picked.len();
        let label = match count {
            0 => "Add clips".to_owned(),
            1 => "Add 1 clip".to_owned(),
            n => format!("Add {n} clips"),
        };
        let add = ui
            .add_enabled_ui(count > 0 && !blocked, |ui| {
                button(ui, rect(edge - 180., 108., 180., 44.), label, count > 0)
            })
            .inner;
        if add || count > 0 && !blocked && ui.input(|i| i.key_pressed(Key::Enter)) {
            return Verdict::Chosen(std::mem::take(&mut chooser.picked));
        }
        if button(ui, rect(edge - 316., 108., 124., 44.), "Cancel", false)
            || !blocked && ui.input(|i| i.key_pressed(Key::Escape))
        {
            return Verdict::Cancelled;
        }
        if button(
            ui,
            rect(edge - 484., 108., 156., 44.),
            "From a folder",
            false,
        ) && let Ok(Some(file)) = player::pick(self.owner, 7)
        {
            chooser.press(&file);
        }
        // Files from elsewhere have no tile, so they are named here.
        let others: Vec<_> = (chooser.picked.iter().enumerate())
            .filter(|(_, p)| !self.clips.iter().any(|c| c.path == **p))
            .map(|(i, p)| {
                let name = p.file_name().unwrap_or_default().to_string_lossy();
                format!("{}  {}", i + 1, recorder::short(&name, 28))
            })
            .collect();
        if !others.is_empty() {
            let room = ((area.width() - 56.) / 8.) as usize;
            let line = recorder::short(&others.join("     "), room);
            text(ui, 52., 186., line, 16., WHITE);
        }
        let mut ids: Vec<_> = (0..self.clips.len()).collect();
        ids.sort_by_key(|&i| std::cmp::Reverse(self.clips[i].modified));
        let view = Rect::from_min_max(pos2(44., 206.), area.max - vec2(16., 16.));
        if ids.is_empty() {
            text(ui, 52., 240., "No clips in this folder yet.", 18., MUTED);
            return Verdict::Waiting;
        }
        let cols = ((view.width() / 262.) as usize).max(1);
        let width = (view.width() - 12.) / cols as f32;
        let height = (width - 14.) * 9. / 16.;
        let mut body = ui.new_child(UiBuilder::new().max_rect(view).id_salt("chooser"));
        body.set_clip_rect(view.intersect(ui.clip_rect()));
        body.spacing_mut().item_spacing.y = 0.;
        let shown = ScrollArea::vertical()
            .auto_shrink([false, false])
            .vertical_scroll_offset(chooser.scroll)
            .show_rows(
                &mut body,
                height + 44.,
                ids.len().div_ceil(cols),
                |ui, rows| {
                    let first = (rows.start * cols).min(ids.len());
                    let visible = &ids[first..(rows.end * cols).min(ids.len())];
                    if self.previews.len() > 60 {
                        (self.previews)
                            .retain(|key, _| visible.iter().any(|&i| self.clips[i].id == *key));
                    }
                    let top = ui.cursor().top();
                    for (j, &index) in visible.iter().enumerate() {
                        let r = rect(
                            view.left() + 6. + (j % cols) as f32 * width,
                            top + 6. + (j / cols) as f32 * (height + 44.),
                            width - 14.,
                            height,
                        );
                        ui.push_id(index, |ui| self.pickable(ui, index, r, chooser, blocked));
                    }
                },
            );
        chooser.scroll = shown.state.offset.y;
        Verdict::Waiting
    }
    fn pickable(&mut self, ui: &Ui, index: usize, r: Rect, chooser: &mut Chooser, blocked: bool) {
        let path = self.clips[index].path.clone();
        let title = self.title(&self.clips[index]).to_owned();
        let hit = interaction(ui, r, &format!("Choose {title}"));
        let hover = tween(ui, hit.id.with("over"), hit.hovered() || hit.has_focus());
        if hit.clicked() && !blocked {
            chooser.press(&path);
        }
        let place = chooser.place(&path);
        let lit = tween(ui, hit.id.with("lit"), place.is_some());
        let r = r.translate(vec2(0., -2. * hover));
        let length = self.cover(ui, index, r, hover, hit.id);
        let p = ui.painter();
        let ink = WHITE.gamma_multiply(lit.max(hover * 0.6));
        p.rect_stroke(r, 16, Stroke::new(1.5 + lit, ink), StrokeKind::Inside);
        if let Some(place) = place {
            let spot = r.right_top() + vec2(-22., 22.);
            p.circle_filled(spot, 15., WHITE);
            let font = FontId::proportional(17.);
            p.text(spot, Align2::CENTER_CENTER, place + 1, font, Color32::BLACK);
        }
        // The date says enough where a clip has no title of its own.
        let title = title.replacen("Highlight reel", "Reel", 1);
        let name = title.strip_prefix("Replay").map_or(&*title, str::trim);
        let room = ((r.width() - 60.) / 8.) as usize;
        let name = recorder::short(name, room);
        text(ui, r.left() + 3., r.bottom() + 17., name, 16., WHITE);
        right(ui, r.right() - 3., r.bottom() + 17., length, 15., MUTED);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clips_keep_the_order_of_clicks() {
        let mut c = Chooser::new(3);
        for name in ["b", "a", "c", "d"] {
            c.press(Path::new(name));
        }
        assert_eq!(c.picked, ["b", "a", "c"].map(PathBuf::from));
        c.press(Path::new("b"));
        c.press(Path::new("d"));
        assert_eq!(c.place(Path::new("a")), Some(0));
        assert_eq!(c.place(Path::new("d")), Some(2));
        assert_eq!(c.place(Path::new("b")), None);
    }
}
