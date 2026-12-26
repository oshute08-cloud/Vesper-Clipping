//! The picture under the playhead as SDR and as the HDR export will have it,
//! next to each other. Both are real exports of a moment, so nothing in them
//! can differ from the finished video.
use super::*;

pub(super) struct Sides {
    sdr: TextureHandle,
    hdr: TextureHandle,
    /// Nits of the brightest spot.
    most: f32,
}
type Made = Option<([ColorImage; 2], f32)>;
#[derive(Default)]
pub(super) struct Bright {
    coming: Option<Receiver<Made>>,
    sides: Option<Sides>,
    /// What they were made from. Anything else on screen closes them.
    of: Option<(i64, edit::Look)>,
    /// The last try led nowhere.
    failed: bool,
}
/// Pictures before the one that is shown. HDR needs a moment to tell what is
/// part of the game and what only lies over it.
const BEFORE: i64 = 45;
/// What a screen of its own brightness shows as white. Anything brighter gets
/// pressed into the rest, so both sides are darker than usual.
const WHITE: f32 = 0.42;
fn shown(nits: f32) -> u8 {
    let v = nits / 203. * WHITE;
    let v = if v < 0.6 { v } else { 1. - 0.16 / (v - 0.2) };
    (v.clamp(0., 1.).powf(1. / 2.2) * 255.).round() as u8
}
/// The last picture of a video in nits, as red, green and blue.
fn light(video: &Path, size: [usize; 2], hdr: bool, late: f64) -> Option<Vec<[f32; 3]>> {
    let [w, h] = size;
    // BT.1886 is not what games and phones assume, so SDR is taken as sRGB.
    let from = if hdr {
        "npl=1000"
    } else {
        "npl=203:tin=iec61966-2-1:min=bt709:pin=bt709"
    };
    let mut command = Command::new(recorder::root().join(".tools/ffmpeg.exe"));
    let filters = format!(
        "scale={w}:{h}:flags=area,zscale=t=linear:{from},format=gbrpf32le,zscale=p=bt709,\
         format=gbrpf32le"
    );
    let data = command
        .creation_flags(0x0800_0000)
        .args([
            "-v",
            "error",
            "-nostdin",
            "-ss",
            &format!("{late:.4}"),
            "-i",
        ])
        .arg(video)
        .args([
            "-frames:v",
            "1",
            "-vf",
            &filters,
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?
        .stdout;
    let count = w * h;
    let all: Vec<f32> = (data.as_chunks::<4>().0.iter())
        .map(|b| f32::from_le_bytes(*b) * if hdr { 1000. } else { 203. })
        .collect();
    // The planes are green, blue, red.
    (all.len() == 3 * count).then(|| {
        (0..count)
            .map(|i| [all[2 * count + i], all[i], all[count + i]])
            .collect()
    })
}
/// Run the exporter on a small order and return its video.
fn export(order: &export::Order, stop: &AtomicBool) -> Option<PathBuf> {
    let mut child = Command::new(join::own_program().ok()?)
        .creation_flags(0x0800_4000)
        .args(["--work", "export"])
        .env("VESPER_NOTES", details::notes_file())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut input = child.stdin.take()?;
    let mut line = serde_json::to_vec(order).ok()?;
    line.push(b'\n');
    std::io::Write::write_all(&mut input, &line).ok()?;
    let mut input = Some(input);
    let done = loop {
        if let Some(status) = child.try_wait().ok()? {
            break status;
        }
        if stop.load(Ordering::Relaxed) {
            // The exporter ends by itself then.
            input = None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    drop(input);
    done.success()
        .then(|| order.folder.join(work::name_of(order).unwrap_or_default()))
}
fn make(orders: [export::Order; 2], frames: i64, stop: &AtomicBool) -> Made {
    let [plain, tall] = &orders;
    let _ = std::fs::create_dir_all(&plain.folder);
    // Both at once. They are short.
    let videos = std::thread::scope(|scope| {
        let first = scope.spawn(|| export(plain, stop));
        let second = export(tall, stop);
        Some((first.join().ok()??, second?))
    });
    let result = videos.and_then(|(plain, tall)| {
        let streams = work::mp4::read(&tall).ok()?;
        let video = streams.first()?;
        let wide = video.width as f32 / video.height as f32;
        let size = if wide > 1. {
            [960, (960. / wide) as usize & !1]
        } else {
            [(960. * wide) as usize & !1, 960]
        };
        let late = (video.seconds - 1.5 * video.seconds / frames.max(2) as f64).max(0.);
        let (sdr, hdr) = (
            light(&plain, size, false, late)?,
            light(&tall, size, true, late)?,
        );
        // Brightness, not the largest of three colours.
        let bright = |c: &[f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let most = hdr.iter().map(bright).fold(0_f32, f32::max);
        let picture = |all: &[[f32; 3]]| {
            let bytes: Vec<u8> = all.iter().flatten().map(|v| shown(*v)).collect();
            ColorImage::from_rgb(size, &bytes)
        };
        Some(([picture(&sdr), picture(&hdr)], most))
    });
    let _ = std::fs::remove_dir_all(&plain.folder);
    result
}

impl Bright {
    pub fn open(&self) -> bool {
        self.sides.is_some() || self.coming.is_some()
    }
}
impl Studio {
    /// Make both sides for the picture under the playhead, or close them.
    pub(super) fn compare_light(&mut self, ctx: &Context) {
        if self.bright.sides.take().is_some() || self.bright.coming.is_some() {
            self.bright = Bright::default();
            return;
        }
        if !self.whole() {
            return;
        }
        self.pause();
        let at = self.position() as i64;
        let Some(p) = &self.project else {
            return;
        };
        let (piece, frame) = p.edit.source(at);
        let [a, b] = p.edit.spans[piece];
        // Only this moment, with everything that lies over it.
        let mut edit = p.edit.clone();
        let shot = *p.edit.shot(piece);
        edit.set_spans(vec![[(frame - BEFORE).max(a), (frame + 1).min(b)]]);
        *edit.shot_mut(0) = edit::Shot {
            enter: Enter::Cut,
            hold: 0,
            speed: 100,
            punch: false,
            shake: false,
            ..shot
        };
        edit.look = edit::Look {
            songs: vec![],
            speed: 100,
            blur: 0,
            megabytes: 0,
            height: edit.look.height.min(1080),
            ending: false,
            ..edit.look
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |t| t.as_nanos());
        let folder = std::env::temp_dir().join(format!("vesper-light-{now}"));
        let clip = (&*p.path, "", p.bytes);
        let order = |hdr: bool| {
            let mut edit = edit.clone();
            edit.look.hdr = hdr;
            origin::order(clip, &p.clip, &edit, vec![], &folder)
        };
        let orders = [order(false), order(true)];
        let frames = edit.len() * i64::from(edit.look.rate) / i64::from(p.clip.fps);
        self.bright.of = Some((frame, p.edit.look.clone()));
        let (tx, rx) = mpsc::channel();
        self.bright.coming = Some(rx);
        self.note = "Making both pictures…".into();
        let (stop, ctx) = (self.stop.clone(), ctx.clone());
        self.composer.run(move || {
            let _ = tx.send(make(orders, frames, &stop));
            ctx.request_repaint();
        });
    }
    /// For review renders. The first call asks for both sides.
    pub fn bright_ready(&mut self, ctx: &Context) -> bool {
        if !self.bright.open() && self.bright.of.is_none() && !self.bright.failed {
            self.compare_light(ctx);
        }
        self.bright.sides.is_some() || self.bright.failed
    }
    /// Draw both sides over the picture. The pointer moves the line between.
    pub(super) fn show_light(&mut self, ui: &Ui, out: Rect) {
        if let Some(Ok(made)) = self.bright.coming.as_ref().map(|rx| rx.try_recv()) {
            self.bright.coming = None;
            let Some((pictures, most)) = made else {
                self.note = "This picture could not be made".into();
                self.bright = Bright {
                    failed: true,
                    ..Bright::default()
                };
                return;
            };
            let [sdr, hdr] = pictures.map(|picture| {
                ui.ctx()
                    .load_texture("studio-light", picture, TextureOptions::LINEAR)
            });
            self.note = "Both sides are dimmed alike".into();
            self.bright.sides = Some(Sides { sdr, hdr, most });
        }
        let frame = self.movie.as_ref().map_or(-1, |m| m.head() as i64);
        let look = self.project.as_ref().map(|p| &p.edit.look);
        let same = (self.bright.of.as_ref()).is_some_and(|(f, l)| *f == frame && Some(l) == look);
        if !same {
            if self.bright.of.is_some() {
                self.bright = Bright::default();
                self.note.clear();
            }
            return;
        }
        let Some(sides) = &self.bright.sides else {
            return;
        };
        let map = (ui.ctx())
            .layer_transform_to_global(ui.layer_id())
            .unwrap_or_default();
        let over = ui
            .input(|i| i.pointer.hover_pos())
            .map(|p| map.inverse() * p);
        let part = over.filter(|p| out.contains(*p)).map_or(0.5, |p| {
            ((p.x - out.left()) / out.width()).clamp(0.02, 0.98)
        });
        let line = out.left() + part * out.width();
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(out));
        for (texture, from, to) in [(&sides.sdr, 0., part), (&sides.hdr, part, 1.)] {
            let area = Rect::from_min_max(
                pos2(out.left() + from * out.width(), out.top()),
                pos2(out.left() + to * out.width(), out.bottom()),
            );
            let uv = Rect::from_min_max(pos2(from, 0.), pos2(to, 1.));
            painter.image(texture.id(), area, uv, Color32::WHITE);
        }
        painter.line_segment(
            [pos2(line, out.top()), pos2(line, out.bottom())],
            Stroke::new(2_f32, Color32::WHITE),
        );
        let label = |x: f32, align: Align2, words: String| {
            let at = pos2(x, out.top() + 14.);
            let font = FontId::proportional(14.);
            let shape = painter.layout_no_wrap(words, font, Color32::WHITE);
            let r = align.anchor_size(at, shape.size() + vec2(16., 8.));
            painter.rect_filled(r, 8, Color32::from_black_alpha(170));
            painter.galley(r.min + vec2(8., 4.), shape, Color32::WHITE);
        };
        label(line - 10., Align2::RIGHT_TOP, "SDR".into());
        label(
            line + 10.,
            Align2::LEFT_TOP,
            format!("HDR · {:.0} nits", sides.most),
        );
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn brighter_light_never_looks_darker() {
        let all: Vec<_> = (0..=1000).map(|n| shown(n as f32)).collect();
        assert!(all.windows(2).all(|w| w[0] <= w[1]));
        assert!(all[0] == 0 && all[203] < 180 && all[1000] > 235 && all[1000] > all[500]);
    }
}
