//! The input overlay on screen: for Studio, which can move it, and for the
//! Library's player, which only shows it.
use super::*;
use inputs::Floating;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

/// The input overlay as it was drawn last.
#[derive(Default)]
pub struct Overlay {
    track: Option<(PathBuf, Option<inputs::Track>)>,
    board: Option<inputs::Board>,
    pose: inputs::Pose,
    picture: Option<TextureHandle>,
}
impl Overlay {
    /// Its picture this many seconds into the clip, about this many pixels wide.
    pub fn picture(
        &mut self,
        ctx: &Context,
        file: &Path,
        seconds: f64,
        wide: f32,
    ) -> Option<TextureId> {
        if self.track.as_ref().is_none_or(|t| t.0 != file) {
            self.track = Some((file.into(), inputs::Track::open(file)));
        }
        let pose = self.track.as_ref()?.1.as_ref()?.pose(seconds);
        // Steps keep a drag from drawing every key again.
        let wide = (wide / 80.).ceil() as usize * 80;
        let fresh = self.board.as_ref().is_none_or(|b| b.width != wide);
        if fresh {
            self.board = inputs::Board::new(wide);
        }
        if fresh || self.picture.is_none() || pose != self.pose {
            let board = self.board.as_mut()?;
            let pixels = board.draw(&pose, 1.);
            let size = [board.width, board.height];
            let image = ColorImage::from_rgba_premultiplied(size, &pixels);
            match &mut self.picture {
                Some(p) => p.set(image, TextureOptions::LINEAR),
                None => {
                    let name = "input-overlay";
                    self.picture = Some(ctx.load_texture(name, image, TextureOptions::LINEAR));
                }
            }
            self.pose = pose;
        }
        self.picture.as_ref().map(TextureHandle::id)
    }
}
/// The webcam of a clip on screen. Its pictures are read once, on a thread.
#[derive(Default)]
pub struct Camera {
    file: PathBuf,
    track: Option<webcam::Track>,
    film: Option<webcam::Film>,
    reading: Option<Receiver<Option<webcam::Film>>>,
    shown: Option<(usize, usize)>,
    picture: Option<TextureHandle>,
}
impl Camera {
    /// Whether its pictures are still being read.
    pub fn waits(&self) -> bool {
        self.reading.is_some()
    }
    /// Its picture this many seconds into the clip. None while it is read and
    /// where the camera was off.
    pub fn picture(&mut self, ctx: &Context, file: &Path, seconds: f64) -> Option<TextureId> {
        if self.file != file {
            *self = Self {
                file: file.into(),
                track: webcam::Track::open(file),
                ..Self::default()
            };
            if let Some(track) = self.track.clone() {
                let (tx, rx) = std::sync::mpsc::channel();
                self.reading = Some(rx);
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(webcam::Film::load(&track, 480, 5));
                    ctx.request_repaint();
                });
            }
        }
        if let Some(Ok(film)) = self.reading.as_ref().map(Receiver::try_recv) {
            (self.film, self.reading) = (film, None);
        }
        let number = self.track.as_ref()?.picture(seconds)?;
        if self.shown != Some(number) {
            let picture = self.film.as_ref()?.picture(number)?;
            let size = [picture.width() as usize, picture.height() as usize];
            let image = ColorImage::from_rgb(size, picture.as_raw());
            match &mut self.picture {
                Some(p) => p.set(image, TextureOptions::LINEAR),
                None => {
                    self.picture = Some(ctx.load_texture("webcam", image, TextureOptions::LINEAR))
                }
            }
            self.shown = Some(number);
        }
        self.picture.as_ref().map(TextureHandle::id)
    }
}

/// The overlay of a clip in the Library's player.
pub struct View {
    place: inputs::Place,
    overlay: Overlay,
    pub on: bool,
}
impl View {
    /// Nothing for a clip without inputs.
    pub fn find(clip: &Path) -> Option<Self> {
        let file = inputs::file(&details::notes_file(), clip)?;
        let home = library::settings().join("studio");
        Self::of(file, studio::placed(&home, clip))
    }
    pub fn of(file: PathBuf, place: inputs::Place) -> Option<Self> {
        let track = inputs::Track::open(&file)?;
        let mut place = inputs::Place { file, ..place };
        if !place.fits() {
            place = inputs::Place {
                file: place.file,
                ..Default::default()
            };
        }
        Some(Self {
            overlay: Overlay {
                track: Some((place.file.clone(), Some(track))),
                ..Default::default()
            },
            place,
            on: library::read(&Self::choice()).unwrap_or(true),
        })
    }
    fn choice() -> PathBuf {
        library::settings().join("input-view.json")
    }
    /// The next clip starts the same way.
    pub fn toggle(&mut self) {
        self.on = !self.on;
        if !cfg!(test) {
            let _ = library::store(&Self::choice(), &self.on);
        }
    }
    /// Draw it over the picture in `video`, this many seconds into the clip.
    /// `room` is how wide the picture gets, which may still be growing.
    pub fn show(&mut self, ui: &Ui, video: Rect, room: f32, seconds: f64) {
        if !self.on {
            return;
        }
        let [x, y, w, h] = self.place.lies(video.width(), video.height());
        let r = Rect::from_min_size(video.min + vec2(x, y), vec2(w, h));
        let global = (ui.ctx().layer_transform_to_global(ui.layer_id())).unwrap_or_default();
        let grown = room / video.width().max(1.);
        let wide = w * grown * ui.ctx().pixels_per_point() * global.scaling;
        let picture = (self.overlay).picture(ui.ctx(), &self.place.file, seconds, wide);
        if let Some(id) = picture {
            let whole = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
            let clear = Color32::WHITE.gamma_multiply(self.place.opacity as f32 / 100.);
            ui.painter().image(id, r, whole, clear);
        }
    }
}

/// Made-up inputs for review renders, so they never show what someone pressed.
pub fn demo(file: &Path, pad: bool) {
    let step = inputs::Step {
        who: if pad { inputs::PAD } else { inputs::KEYS },
        held: if pad {
            1 << 12
        } else {
            1 << 8 | 1 << 18 | 1 << 26
        },
        axes: if pad { [0, 80, -40, 72, 0, 0] } else { [0; 6] },
        ..Default::default()
    };
    let track = inputs::Track {
        clip: PathBuf::new(),
        steps: vec![step],
    };
    let _ = track.store(file);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_library_shows_inputs_only_where_there_are_some() {
        let file = std::env::temp_dir().join(format!("vesper-view-{}.json", std::process::id()));
        assert!(View::of(file.clone(), Default::default()).is_none());
        demo(&file, false);
        // A place that cannot be right gives way to the usual one.
        let odd = inputs::Place {
            size: 900.,
            ..Default::default()
        };
        let mut view = View::of(file.clone(), odd).unwrap();
        assert_eq!(view.place.size, inputs::Place::default().size);
        view.on = true;
        let ctx = Context::default();
        let drawn = |view: &mut View| {
            let out = ctx.run(RawInput::default(), |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    view.show(ui, rect(0., 0., 640., 360.), 1280., 1.);
                });
            });
            (out.shapes.iter())
                .filter(|s| match &s.shape {
                    Shape::Mesh(m) => m.texture_id != TextureId::default(),
                    Shape::Rect(r) => r.brush.is_some(),
                    _ => false,
                })
                .count()
        };
        assert_eq!(drawn(&mut view), 1);
        // Drawn for the size it grows to, so it is not made again on the way.
        assert_eq!(view.overlay.board.as_ref().unwrap().width, 320);
        view.toggle();
        assert_eq!(drawn(&mut view), 0);
        std::fs::remove_file(file).unwrap();
    }
}
