//! Render the player's states for lab/review-ui.ps1 with real pointer input.
use super::*;

/// Name, fullscreen, and pointer position in a 1600 x 900 window.
const SHOTS: [(&str, bool, Option<Pos2>); 7] = [
    ("Player", false, None),
    ("Player-full", true, None),
    ("Player-speed", true, Some(pos2(302., 829.))),
    ("Player-rate", true, Some(pos2(302., 829.))),
    ("Player-scrub", true, Some(pos2(700., 779.))),
    ("Player-clear", true, None),
    ("Customise", false, Some(pos2(708., 538.))),
];
#[derive(Default)]
pub struct Reel {
    step: usize,
    since: Option<Instant>,
    pending: bool,
    held: bool,
    pointer: Option<Pos2>,
}
impl Reel {
    pub fn point(&mut self, input: &mut RawInput) {
        let Some((name, _, target)) = SHOTS.get(self.step) else {
            return;
        };
        let elapsed = self.since.map_or(0., |s| s.elapsed().as_secs_f32());
        // Click the speed control twice, then hold the timeline and creep.
        let mut pos = target.unwrap_or(pos2(-50., -50.));
        let press = match *name {
            "Player-speed" => (0.2..0.3).contains(&elapsed),
            "Player-rate" => {
                pos = pos2(646., 717.);
                (0.2..0.3).contains(&elapsed)
            }
            "Player-scrub" => {
                pos.x += (elapsed - 0.4).max(0.) * 40.;
                elapsed > 0.2
            }
            // Shrink the first widget from its lower right corner.
            "Customise" => {
                pos -= vec2(80., 62.) * ((elapsed - 0.4) * 2.).clamp(0., 1.);
                elapsed > 0.2
            }
            _ => false,
        };
        if self.pointer != Some(pos) {
            self.pointer = Some(pos);
            input.events.push(Event::PointerMoved(pos));
        }
        if press != self.held {
            self.held = press;
            input.events.push(Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: press,
                modifiers: Modifiers::NONE,
            });
        }
    }
}
impl App {
    pub fn render_clip(&mut self, ctx: &Context) {
        let (Some(reel), Some(dir)) = (&mut self.reel, &self.review) else {
            return;
        };
        let since = *reel.since.get_or_insert_with(Instant::now);
        let shot = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = shot {
            let bytes: Vec<_> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
            image::save_buffer(
                dir.join(format!("{}.png", SHOTS[reel.step].0)),
                &bytes,
                image.width() as u32,
                image.height() as u32,
                image::ColorType::Rgba8,
            )
            .expect("write review image");
            reel.step += 1;
            reel.since = None;
            reel.pending = false;
        } else if !reel.pending && since.elapsed() > Duration::from_millis(1200) {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            reel.pending = true;
        }
        let shot = SHOTS.get(reel.step);
        if shot.is_some_and(|s| s.0 == "Customise") {
            if !self.workspace.editing() {
                self.go(0);
                self.workspace.begin(0);
            }
            self.draw(ctx);
            ctx.request_repaint();
            return;
        }
        let movie = self.shelf.as_mut().and_then(|s| s.player.as_mut());
        let (Some(&(name, full, _)), Some(movie)) = (shot, movie) else {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            self.quit = true;
            return;
        };
        movie.fullscreen = full;
        movie.review(name == "Player-clear");
        self.draw(ctx);
        ctx.request_repaint();
    }
}
