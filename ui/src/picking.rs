//! Choosing several clips in the Library, and what can be done with them.
use super::*;

/// The places of a tile that choose its clip: the circle in its corner and
/// what is written below. True when one of them was clicked. `r` is where the
/// tile rests, not where it is drawn while the pointer is on it.
pub(super) fn mark(ui: &Ui, r: Rect, below: f32, words: &str) -> bool {
    let spot = Rect::from_center_size(r.right_top() + vec2(-24., 24.), Vec2::splat(46.));
    let title = Rect::from_min_size(r.left_bottom(), vec2(r.width(), below));
    let hit = interaction(ui, spot, words).on_hover_text(words);
    let under = ui.interact(title, hit.id.with("title"), Sense::click());
    let under = under.on_hover_cursor(CursorIcon::PointingHand);
    let over = tween(ui, hit.id.with("ring"), hit.hovered() || under.hovered());
    let glow = Color32::from_white_alpha((70. * over) as u8);
    ui.painter().circle_filled(spot.center(), 20., glow);
    hit.clicked() || under.clicked()
}
impl Library {
    /// Some clips already chosen, for review renders.
    pub fn pose_pick(&mut self, on: bool) {
        if on != self.picked.is_some() {
            let ids = [1, 0, 4].iter().filter_map(|&i| self.clips.get(i));
            self.picked = on.then(|| ids.map(|c| c.id.clone()).collect());
        }
    }
    /// Choose a clip, or let go of it again.
    pub(super) fn pick(&mut self, id: &str) {
        let picked = self.picked.get_or_insert_default();
        if let Some(i) = picked.iter().position(|p| p == id) {
            picked.remove(i);
        } else {
            picked.push(id.to_owned());
        }
    }
    /// Draws the circle that chooses a clip, while some are being chosen. The
    /// words below the picture do the same, and the picture itself still plays.
    pub(super) fn pickable_tile(
        &mut self,
        ui: &Ui,
        id: &str,
        (still, r): (Rect, Rect),
        hit: &Response,
    ) -> bool {
        let ctrl = hit.clicked() && ui.input(|i| i.modifiers.ctrl);
        if ctrl || self.picked.is_some() && mark(ui, still, shelf::WORDS - 14., "Select this clip")
        {
            self.pick(id);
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
    /// Starts to drag a clip out of the window, with all chosen ones if it is
    /// one of them.
    pub(super) fn pull(&mut self, ui: &Ui, id: &str, choosing: bool, hit: &Response) {
        // Any less is still a click.
        let click = ui.ctx().options(|o| o.input_options.max_click_dist);
        // egui also calls it a drag when the button is only held for a while.
        let moved = ui.input(|i| {
            let ends = i.pointer.press_origin().zip(i.pointer.latest_pos());
            ends.is_some_and(|(from, to)| from.distance(to) > click)
        });
        if !moved || !hit.dragged_by(PointerButton::Primary) {
            return;
        }
        let one = [id.to_owned()];
        let picked = self
            .picked
            .as_deref()
            .filter(|p| choosing && p.contains(&one[0]));
        let files = picked.unwrap_or(&one).iter();
        self.pulled = files
            .filter_map(|id| self.clips.iter().find(|c| c.id == *id))
            .map(|c| c.path.clone())
            .collect();
    }
    /// Let Windows carry the dragged clips. It only returns once they are
    /// dropped, so this comes after everything else in a frame.
    pub fn hand_over(&mut self, ctx: &Context) {
        let files = std::mem::take(&mut self.pulled);
        if files.is_empty() || self.owner == 0 {
            return;
        }
        if !player::drag(self.owner, &files) {
            self.error = "Windows could not take this clip.".into();
        }
        self.handed = true;
        ctx.request_repaint();
    }
    /// Windows keeps the end of a drag to itself, so tell egui about it.
    pub fn let_go(&mut self, input: &mut RawInput) {
        if !std::mem::take(&mut self.handed) {
            return;
        }
        // Our own clips, dropped on the window they came from.
        input.dropped_files.clear();
        let release = Event::PointerButton {
            pos: Pos2::ZERO,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        };
        // Before anything the pointer did since.
        input.events.splice(0..0, [release, Event::PointerGone]);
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
            0 => "Press the circles to select".to_owned(),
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
            let stay = paths.into_iter().filter(|p| !studio::discard(p)).collect();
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
    fn a_drag_takes_the_chosen_clips_and_a_click_still_opens() {
        let ctx = Context::default();
        let mut app = App::new(&ctx);
        app.go(1);
        let mut lib = Library::load();
        // Never read the real folder instead, however slow this PC is.
        lib.last = Some(Instant::now() + Duration::from_secs(3600));
        for i in 0..9 {
            let name = format!("missing {i}.mp4");
            lib.previews.insert(name.clone(), (None, 1.));
            lib.clips.push(super::super::tests::clip(&name, 1, i));
        }
        app.shelf = Some(lib);
        let draw = |app: &mut App, events: Vec<Event>| {
            let mut input = RawInput {
                events,
                screen_rect: Some(rect(0., 0., 1400., 860.)),
                ..Default::default()
            };
            app.shelf.as_mut().unwrap().let_go(&mut input);
            let _ = ctx.run(input, |ctx| app.draw(ctx));
        };
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let (from, to) = (pos2(250., 320.), pos2(300., 330.));
        let lib = |app: &mut App| -> Vec<PathBuf> {
            std::mem::take(&mut app.shelf.as_mut().unwrap().pulled)
        };
        for _ in 0..3 {
            draw(&mut app, vec![Event::PointerMoved(from)]);
        }
        // A few points are still a click. There is no such file to play.
        draw(&mut app, vec![button(from, true)]);
        draw(&mut app, vec![Event::PointerMoved(from + vec2(3., 2.))]);
        assert!(lib(&mut app).is_empty());
        draw(&mut app, vec![button(from + vec2(3., 2.), false)]);
        draw(&mut app, vec![]);
        assert_eq!(app.shelf.as_ref().unwrap().error, UNPLAYABLE);
        app.shelf.as_mut().unwrap().error.clear();
        // One clip.
        draw(
            &mut app,
            vec![Event::PointerMoved(from), button(from, true)],
        );
        draw(&mut app, vec![Event::PointerMoved(to)]);
        let one = lib(&mut app);
        assert!(one.len() == 1 && one[0].to_string_lossy().starts_with("missing"));
        // Windows drops it back on this window and hides the end of the drag.
        app.shelf.as_mut().unwrap().handed = true;
        let mut input = RawInput {
            dropped_files: vec![DroppedFile::default()],
            ..Default::default()
        };
        app.shelf.as_mut().unwrap().let_go(&mut input);
        assert!(input.dropped_files.is_empty());
        draw(&mut app, input.events);
        draw(&mut app, vec![Event::PointerMoved(from)]);
        assert!(!ctx.input(|i| i.pointer.any_down()) && lib(&mut app).is_empty());
        assert!(app.shelf.as_ref().unwrap().error.is_empty());
        // All chosen clips, in their order, if the dragged one is among them.
        let all = [PathBuf::from("missing 5.mp4"), one[0].clone()];
        let ids: Vec<_> = all.iter().map(|p| p.display().to_string()).collect();
        for (picked, wanted) in [(&ids[..], &all[..]), (&ids[..1], &one[..])] {
            app.shelf.as_mut().unwrap().picked = Some(picked.to_vec());
            draw(
                &mut app,
                vec![Event::PointerMoved(from), button(from, true)],
            );
            draw(&mut app, vec![Event::PointerMoved(to)]);
            assert_eq!(lib(&mut app), wanted);
            draw(&mut app, vec![button(to, false)]);
            // The drag chose nothing and opened nothing.
            let shelf = app.shelf.as_ref().unwrap();
            assert_eq!(shelf.picked.as_deref(), Some(picked));
            assert!(shelf.error.is_empty());
        }
    }
    /// A tile rises a little under the pointer. What lies on it has to take a
    /// click whether that is animated, sudden or still under way.
    #[test]
    fn everything_on_a_tile_takes_a_click_at_any_speed_of_animation() {
        for speed in [0., 0.03, 0.05, 0.1, 0.155, 0.3] {
            let ctx = Context::default();
            let mut app = App::new(&ctx);
            ctx.all_styles_mut(|s| s.animation_time = speed);
            app.go(1);
            let mut lib = Library::load();
            lib.last = Some(Instant::now() + Duration::from_secs(3600));
            for i in 0..9 {
                let name = format!("missing {i}.mp4");
                lib.previews.insert(name.clone(), (None, 1.));
                let clip = super::super::tests::clip(&name, 1, i);
                lib.details.pretend(&clip.id, "Game");
                lib.clips.push(clip);
            }
            let shapes = [lib.clips[0].shape; 9];
            let line = &shelf::lines(&shapes, 1342., 3)[0];
            let (_, tile) = shelf::tiles(line, &shapes, 25., 210. + line.top)
                .next()
                .unwrap();
            app.shelf = Some(lib);
            let draw = |app: &mut App, events: Vec<Event>| {
                let input = RawInput {
                    events,
                    screen_rect: Some(rect(0., 0., 1400., 860.)),
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| app.draw(ctx));
            };
            // From the middle of the tile, where it has risen.
            let press = |app: &mut App, at: Pos2| {
                let button = |pressed| Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                };
                for _ in 0..20 {
                    draw(app, vec![Event::PointerMoved(tile.center())]);
                }
                draw(app, vec![Event::PointerMoved(at)]);
                draw(app, vec![button(true)]);
                draw(app, vec![button(false)]);
                draw(app, vec![]);
                let shelf = app.shelf.as_mut().unwrap();
                let chosen = shelf.picked.as_ref().map(Vec::len);
                (chosen, std::mem::take(&mut shelf.error))
            };
            for _ in 0..20 {
                draw(&mut app, vec![]);
            }
            // The words of the game show only its clips.
            press(&mut app, tile.left_top() + vec2(30., 26.));
            let shelf = app.shelf.as_mut().unwrap();
            assert_eq!(shelf.game.take().as_deref(), Some("Game"), "tag, {speed}");
            let before = shelf.favorites.len();
            press(&mut app, tile.right_bottom() + vec2(-40., 24.));
            let shelf = app.shelf.as_mut().unwrap();
            assert_ne!(shelf.favorites.len(), before, "star, {speed}");
            // While choosing, the picture still plays. The circle and the
            // words below choose.
            shelf.picked = Some(vec![]);
            let circle = tile.right_top() + vec2(-24., 24.);
            let words = tile.left_bottom() + vec2(60., 20.);
            let none = String::new();
            let plays = (Some(0), UNPLAYABLE.to_owned());
            assert_eq!(press(&mut app, tile.center()), plays, "{speed}");
            assert_eq!(press(&mut app, circle), (Some(1), none.clone()), "{speed}");
            assert_eq!(press(&mut app, words), (Some(0), none), "{speed}");
        }
    }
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
