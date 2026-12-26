//! Looks to use again: some for the places clips are posted, and the user's
//! own. A preset holds how a video is made, never what belongs to one clip,
//! such as its words, songs, webcam and the part of the picture in view.
use super::*;
use edit::Look;

const MOST: usize = 40;
const LONGEST: usize = 32;

#[derive(Clone, Copy)]
enum Ready {
    TikTok,
    Bright,
    YouTube,
    Shorts,
    Discord,
}
const READY: [(&str, &str, Ready); 5] = [
    ("TikTok, 120 fps", "vertical, with the copy", Ready::TikTok),
    ("TikTok, HDR", "vertical, bright lights", Ready::Bright),
    ("YouTube", "wide, 1440p, 60 fps", Ready::YouTube),
    ("TikTok, Reels, Shorts", "vertical, 60 fps", Ready::Shorts),
    ("Discord", "10 MB, 60 fps", Ready::Discord),
];
impl Ready {
    fn apply(self, look: &mut Look) {
        let shape = match self {
            Self::YouTube => "wide",
            Self::Discord if look.upright => "tall",
            Self::Discord => "wide",
            _ => "tall",
        };
        if look.shape != shape {
            look.shape = shape.into();
            // An upright clip on a wide video would lose most of itself.
            look.blurred = look.upright && shape == "wide";
        }
        (look.height, look.rate, look.megabytes) = match self {
            Self::TikTok => (1080, 120, 0),
            Self::YouTube => (look.lines.max(1440), 60, 0),
            Self::Discord => (1080, 60, 10),
            _ => (1080, 60, 0),
        };
        look.post = matches!(self, Self::TikTok);
        look.hdr = matches!(self, Self::Bright);
        (look.av1, look.gif) = (false, false);
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Preset {
    name: String,
    look: Look,
}
/// The look `from`, on the clip that `look` belongs to.
fn dress(from: &Look, look: &mut Look) {
    let own = std::mem::take(look);
    *look = Look {
        x: own.x,
        y: own.y,
        caption: own.caption,
        place: own.place,
        song: own.song,
        songs: own.songs,
        layers: own.layers,
        keys: own.keys,
        cam: own.cam,
        cutouts: own.cutouts,
        cut: own.cut,
        upright: own.upright,
        lines: own.lines,
        blank: own.blank,
        ..from.clone()
    };
}
/// The parts of a look that suit any clip.
fn bare(look: &Look) -> Look {
    let mut plain = Look::default();
    dress(look, &mut plain);
    plain
}
/// A few words about a look, for the menu.
fn about(look: &Look) -> String {
    let shape = match look.shape.as_str() {
        "tall" => "vertical",
        "square" => "square",
        "portrait" => "portrait",
        _ => "wide",
    };
    let kind = match look {
        l if l.gif => "GIF".into(),
        l if l.hdr => "HDR".into(),
        l if l.megabytes > 0 => format!("{} MB", l.megabytes),
        l => format!("{} fps", l.rate),
    };
    format!("{shape}, {kind}")
}
impl Studio {
    fn presets_file(&self) -> PathBuf {
        self.home.join("presets.json")
    }
    pub(super) fn load_presets(&mut self) {
        let all = library::read::<Vec<Preset>>(&self.presets_file()).unwrap_or_default();
        self.presets = all.into_iter().filter(|p| p.look.fits()).collect();
    }
    fn wear(&mut self, name: &str, action: impl FnOnce(&mut Look)) {
        let mut missing = "";
        self.change(|e| {
            e.share = true;
            action(&mut e.look);
            if e.look.hdr && !work::tall() {
                e.look.hdr = false;
                missing = ", without HDR. This graphics card cannot make it";
            }
            if e.look.grade.file.as_ref().is_some_and(|f| !f.is_file()) {
                e.look.grade.file = None;
                missing = ", but its colour table is gone";
            }
        });
        self.note = format!("{name}{missing}");
    }
    /// Keep how this video is made under a name. One with the same name goes.
    fn keep_preset(&mut self, name: &str) {
        let Some(p) = &self.project else {
            return;
        };
        let look = bare(&p.edit.look);
        let preset = Preset {
            name: name.into(),
            look,
        };
        match self.presets.iter_mut().find(|p| p.name == name) {
            Some(old) => *old = preset,
            None => self.presets.push(preset),
        }
        self.store_presets(format!("Saved as {name}"));
    }
    fn store_presets(&mut self, done: String) {
        self.note = if library::store(&self.presets_file(), &self.presets).is_ok() {
            done
        } else {
            self.load_presets();
            "Could not save your presets".into()
        };
    }
    /// The button and the menus with every preset.
    pub(super) fn preset_menu(&mut self, ui: &mut Ui, r: Rect) {
        let (id, second) = (ui.id().with("presets"), ui.id().with("presets-gone"));
        if button(ui, r, "Presets", false) {
            self.load_presets();
            bloom::toggle(ui.ctx(), id, r);
        }
        let Some(p) = &self.project else {
            return;
        };
        let (share, look) = (p.edit.share, &p.edit.look);
        let same = |make: &dyn Fn(&mut Look)| {
            let mut other = look.clone();
            make(&mut other);
            share && other == *look
        };
        let ready: Vec<_> = (READY.into_iter())
            .filter(|(_, _, kind)| !matches!(kind, Ready::Bright) || work::tall())
            .collect();
        let mut list: Vec<_> = (ready.iter())
            .map(|(name, note, kind)| bloom::Choice::new(*name, *note, same(&|l| kind.apply(l))))
            .collect();
        list.extend(self.presets.iter().map(|p| {
            let on = same(&|l| dress(&p.look, l));
            bloom::Choice::new(recorder::short(&p.name, 22), about(&p.look), on)
        }));
        let own = ready.len()..list.len();
        list.push(bloom::Choice::new(
            "Save this look…",
            "with your name",
            false,
        ));
        if !own.is_empty() {
            list.push(bloom::Choice::new("Remove one…", "", false));
        }
        match bloom::menu(ui, id, 400., &list) {
            Some(i) if i < own.start => {
                let (name, _, kind) = ready[i];
                self.wear(name, |l| kind.apply(l));
            }
            Some(i) if own.contains(&i) => {
                let Preset { name, look } = self.presets[i - own.start].clone();
                self.wear(&name, |l| dress(&look, l));
            }
            Some(i) if i == own.end => {
                if self.presets.len() < MOST {
                    self.naming = Some(String::new());
                } else {
                    self.note = format!("There is room for {MOST} presets");
                }
            }
            Some(_) => bloom::toggle(ui.ctx(), second, r),
            None => {}
        }
        let gone: Vec<_> = (self.presets.iter())
            .map(|p| bloom::Choice::new(recorder::short(&p.name, 22), "remove", false))
            .collect();
        if let Some(i) = bloom::menu(ui, second, 400., &gone) {
            let name = self.presets.remove(i).name;
            self.store_presets(format!("Removed {name}"));
        }
    }
    /// Asks for the name of a new preset.
    pub fn name_dialog(&mut self, ctx: &Context) {
        let Some(mut name) = self.naming.take() else {
            return;
        };
        let (mut save, mut cancel) = (false, false);
        let away = bloom::dialog(ctx, "name-preset", |ui| {
            ui.set_width(400.);
            ui.label(RichText::new("Save this look").size(23.).color(WHITE));
            ui.add_space(10.);
            let words = "Keeps the shape, size, speed, colours and effects. Words, songs and \
                         pictures stay with this clip.";
            ui.label(RichText::new(words).size(16.).color(MUTED));
            ui.add_space(16.);
            let (field, _) = ui.allocate_exact_size(vec2(400., 42.), Sense::hover());
            surface(ui, field, 20, Surface::Well);
            let entry = ui.put(
                field,
                TextEdit::singleline(&mut name)
                    .id_salt("preset-name")
                    .frame(false)
                    .char_limit(LONGEST)
                    .margin(Margin::symmetric(16, 10))
                    .hint_text(RichText::new("Name").color(MUTED))
                    .font(FontId::proportional(17.)),
            );
            let typed = entry.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if ui.memory(|m| m.focused().is_none()) && !typed {
                entry.request_focus();
            }
            ui.add_space(20.);
            let trimmed = name.trim();
            let ready = !trimmed.is_empty();
            let again = self.presets.iter().any(|p| p.name == trimmed);
            ui.horizontal(|ui| {
                let label = if again { "Replace" } else { "Save" };
                let yes = Button::new(RichText::new(label).size(17.))
                    .fill(Color32::from_gray(64))
                    .corner_radius(14)
                    .min_size(vec2(140., 42.));
                save = ui.add_enabled(ready, yes).clicked() || typed && ready;
                let no = Button::new(RichText::new("Cancel").size(17.)).corner_radius(14);
                cancel = ui.add_sized([104., 42.], no).clicked();
            });
        });
        if save {
            self.keep_preset(name.trim());
        } else if !away && !cancel {
            self.naming = Some(name);
        }
    }
    /// Some presets to show, for review renders.
    pub(super) fn pose_presets(&mut self) {
        self.presets = [("Ranked clips", "tall"), ("Montage", "wide")]
            .map(|(name, shape)| Preset {
                name: name.into(),
                look: Look {
                    shape: shape.into(),
                    ..Look::default()
                },
            })
            .to_vec();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_preset_changes_the_look_and_nothing_of_the_clip() {
        let dir = std::env::temp_dir().join(format!("vesper-presets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = super::super::tests::studio();
        s.home = dir.clone();
        s.change(|e| {
            e.share = true;
            (e.look.shape, e.look.rate, e.look.post) = ("tall".into(), 120, true);
            (e.look.sharpen, e.look.x) = (30, 12.);
            e.look.grade = grade::style("Cinema");
            e.look.layers.push(Layer {
                text: "first".into(),
                ..Layer::default()
            });
        });
        s.keep_preset("Mine");
        let saved = s.project.as_ref().unwrap().edit.look.clone();
        // Another clip, with words and a size of its own.
        let mut other = super::super::tests::studio();
        other.home = dir.clone();
        other.change(|e| {
            (e.look.lines, e.look.x) = (1440, 80.);
            e.look.layers.push(Layer {
                text: "second".into(),
                ..Layer::default()
            });
        });
        let before = other.project.as_ref().unwrap().edit.clone();
        other.load_presets();
        let preset = other.presets[0].clone();
        assert_eq!(preset.name, "Mine");
        other.wear("Mine", |l| dress(&preset.look, l));
        let now = &other.project.as_ref().unwrap().edit;
        let l = &now.look;
        assert!(now.share && l.fits() && l.post && l.grade == saved.grade);
        assert_eq!(
            (l.shape.as_str(), l.rate, l.sharpen, l.lines, l.x),
            ("tall", 120, 30, 1440, 80.)
        );
        assert!(l.layers.len() == 1 && l.layers[0].text == "second");
        // One step back is all of it.
        other.step_back(false);
        assert!(other.project.as_ref().unwrap().edit == before);
        // The same name is replaced, and removing works.
        other.keep_preset("Mine");
        other.keep_preset("Yours");
        other.load_presets();
        assert_eq!(other.presets.len(), 2);
        assert_eq!(other.presets[0].look.rate, before.look.rate);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn ready_made_presets_suit_every_clip() {
        for upright in [false, true] {
            for lines in edit::LINES {
                for (name, _, kind) in READY {
                    let mut look = Look {
                        upright,
                        lines,
                        ..Look::default()
                    };
                    kind.apply(&mut look);
                    assert!(look.fits(), "{name}");
                    let first = look.clone();
                    kind.apply(&mut look);
                    assert!(look == first, "{name} is marked as chosen");
                }
            }
        }
    }
}
