//! Choosing several clips in the Library, and what can be done with them.
use super::*;

impl Library {
    /// Some clips already chosen, for review renders.
    pub fn pose_pick(&mut self, on: bool) {
        if on != self.picked.is_some() {
            let ids = [1, 0, 4].iter().filter_map(|&i| self.clips.get(i));
            self.picked = on.then(|| ids.map(|c| c.id.clone()).collect());
        }
    }
    /// Draws the mark of a chosen clip. True when a click only chose it.
    pub(super) fn pickable_tile(&mut self, ui: &Ui, id: &str, r: Rect, hit: &Response) -> bool {
        let ctrl = ui.input(|i| i.modifiers.ctrl);
        if hit.clicked() && (ctrl || self.picked.is_some()) {
            let picked = self.picked.get_or_insert_default();
            if let Some(i) = picked.iter().position(|p| p == id) {
                picked.remove(i);
            } else {
                picked.push(id.to_owned());
            }
            ui.ctx().request_repaint();
        }
        let Some(picked) = &self.picked else {
            return false;
        };
        let place = picked.iter().position(|p| p == id);
        let lit = tween(ui, hit.id.with("picked"), place.is_some());
        let p = ui.painter();
        let edge = Stroke::new(1.5 + lit, WHITE.gamma_multiply(lit));
        p.rect_stroke(r, 16, edge, StrokeKind::Inside);
        let spot = r.right_top() + vec2(-24., 24.);
        let ring = Stroke::new(1.6_f32, Color32::from_white_alpha(210));
        p.circle(
            spot,
            15.,
            Color32::from_black_alpha(130).lerp_to_gamma(WHITE, lit),
            ring,
        );
        if let Some(place) = place {
            let font = FontId::proportional(17.);
            p.text(spot, Align2::CENTER_CENTER, place + 1, font, Color32::BLACK);
        }
        true
    }
    /// Actions for the chosen clips, in the order they were chosen.
    pub(super) fn pick_bar(&mut self, ui: &mut Ui, bar: Rect, capturing: bool) {
        let ids = self.picked.clone().unwrap_or_default();
        let chosen: Vec<_> = ids
            .iter()
            .filter_map(|id| self.clips.iter().position(|c| c.id == *id))
            .collect();
        let count = chosen.len();
        let gigabytes = chosen.iter().map(|&i| self.clips[i].bytes).sum::<u64>() as f64 / 1e9;
        let label = match count {
            0 => "Click the clips you want".to_owned(),
            n => format!("{n} selected   ·   {gigabytes:.1} GB"),
        };
        text(ui, bar.left(), bar.center().y, label, 17., WHITE);
        let sure = self
            .sure
            .is_some_and(|t| t.elapsed() < Duration::from_secs(4));
        // Starred clips are kept, as they are by the storage limit.
        let starred = |i: &usize| self.favorites.contains(&self.clips[*i].id);
        let kept = chosen.iter().filter(|i| starred(i)).count();
        let delete = match (sure, kept) {
            (false, _) => "Delete".to_owned(),
            (true, 0) => format!("Recycle {count}?"),
            (true, _) => format!("Recycle {}?", count - kept),
        };
        let all = chosen.iter().all(&starred) && count > 0;
        let actions: [(f32, &str, bool, bool); 6] = [
            (128., "Edit together", count > 0, false),
            (62., if all { "Unstar" } else { "Star" }, count > 0, false),
            (96., "Copy files", count > 0, false),
            (62., "Reel", count > 1 && self.joining.is_none(), false),
            (112., &delete, count > kept, sure),
            (70., "Done", true, true),
        ];
        let mut x = bar.right() - actions.iter().map(|a| a.0 + 10.).sum::<f32>() + 10.;
        let mut hit = None;
        for (i, (w, name, ready, lit)) in actions.into_iter().enumerate() {
            let r = rect(x, bar.top(), w, bar.height());
            if ui
                .add_enabled_ui(ready, |ui| button(ui, r, name, lit))
                .inner
            {
                hit = Some(i);
            }
            x += w + 10.;
        }
        let paths: Vec<_> = chosen.iter().map(|&i| self.clips[i].path.clone()).collect();
        match hit {
            Some(0) => {
                self.together = Some(paths);
                self.picked = None;
            }
            Some(1) => {
                for &i in &chosen {
                    let id = self.clips[i].id.clone();
                    if self.favorites.contains(&id) == all {
                        self.star(&id);
                    }
                }
            }
            Some(2) => {
                let files: Vec<&Path> = paths.iter().map(|p| &**p).collect();
                if details::copy_files(&files) {
                    self.picked = None;
                    self.recovery_status = format!("{count} files copied. Paste them anywhere.");
                    self.error.clear();
                } else {
                    self.error = "Another program is using the clipboard.".into();
                }
            }
            Some(3) if capturing => {
                self.error = "Stop recording before making a reel.".into();
                self.picked = None;
            }
            Some(3) => {
                self.reel(ui.ctx(), &chosen);
                self.picked = None;
            }
            Some(4) if sure => {
                self.sure = None;
                self.picked = None;
                let gone = chosen
                    .iter()
                    .filter(|i| !self.favorites.contains(&self.clips[**i].id));
                let gone = gone.map(|&i| self.clips[i].path.clone()).collect();
                self.discard(ui.ctx(), gone);
            }
            Some(4) => {
                self.sure = Some(Instant::now());
                ui.ctx().request_repaint_after(Duration::from_secs(4));
            }
            Some(_) => self.picked = None,
            None => {}
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.picked = None;
        }
    }
    /// Move clips to the Recycle Bin. They leave the page at once.
    pub(super) fn discard(&mut self, ctx: &Context, paths: Vec<PathBuf>) {
        if self.left.is_some() {
            self.error = "Wait until the last clips are gone.".into();
            return;
        }
        self.leaving.clone_from(&paths);
        self.clips.retain(|c| !paths.contains(&c.path));
        let (tx, rx) = mpsc::channel();
        self.left = Some(rx);
        let ctx = ctx.clone();
        // Windows can take a while, above all on another drive.
        self.files.run(move || {
            let stay = paths.into_iter().filter(|p| !details::recycle(p)).collect();
            let _ = tx.send(stay);
            ctx.request_repaint();
        });
    }
    /// See which clips Windows did not take.
    pub(super) fn farewell(&mut self, ctx: &Context) {
        let Some(Ok(stay)) = self.left.as_ref().map(Receiver::try_recv) else {
            return;
        };
        self.left = None;
        self.leaving.clear();
        if !stay.is_empty() {
            self.error = match stay.len() {
                1 => "Windows did not move this clip to the Recycle Bin.".into(),
                n => format!("Windows did not move {n} clips to the Recycle Bin."),
            };
        }
        self.refresh(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clips_leave_the_page_at_once_and_return_if_windows_refuses() {
        let dir = std::env::temp_dir().join(format!("vesper-pick-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let ctx = Context::default();
        let mut lib = Library::load();
        lib.root = dir.clone();
        let gone = dir.join("missing.mp4");
        lib.clips = vec![super::super::tests::clip("missing", 5, 0)];
        lib.clips[0].path = gone.clone();
        lib.discard(&ctx, vec![gone.clone()]);
        assert!(lib.clips.is_empty() && lib.leaving == [gone]);
        let limit = Instant::now() + Duration::from_secs(8);
        while lib.left.is_some() && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(10));
            lib.farewell(&ctx);
        }
        // Recycling a file that is not there fails, and says so.
        assert!(lib.leaving.is_empty() && lib.error.contains("did not move"));
        fs::remove_dir_all(dir).unwrap();
    }
}
