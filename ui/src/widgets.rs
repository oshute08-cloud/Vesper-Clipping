use super::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Card {
    anchor: Option<[f32; 2]>,
    scale: u8,
    hidden: bool,
    tint: u8,
    frost: u8,
}
impl Default for Card {
    fn default() -> Self {
        Self {
            anchor: None,
            scale: 100,
            hidden: false,
            tint: 0,
            frost: 1,
        }
    }
}
#[derive(Default, Clone, Serialize, Deserialize)]
struct Page {
    cards: [Card; 5],
}
/// One backdrop shared by every tab.
#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
struct Background {
    palette: u8,
    picture: Option<PathBuf>,
    dim: u8,
}
impl Background {
    fn valid(&self) -> bool {
        (self.palette as usize) < PAPERS.len() && self.dim < 4
    }
    /// Earlier layouts stored a background per tab. Keep the first one the
    /// user changed, starting from Home.
    fn from_tabs(tabs: Vec<Self>) -> Option<Self> {
        tabs.into_iter()
            .find(|b| b.valid() && *b != Self::default())
    }
    #[cfg(windows)]
    fn load() -> Self {
        let dir = library::settings();
        let file = dir.join("background.json");
        if let Some(saved) = library::read::<Self>(&file).filter(Self::valid) {
            return saved;
        }
        let Some(old) = library::read(&dir.join("workspace.json")).and_then(Self::from_tabs) else {
            return Self::default();
        };
        // Saving a layout drops the old fields, so keep the choice now.
        let _ = library::store(&file, &old);
        old
    }
}
#[derive(Default)]
pub struct Workspace {
    pages: [Page; 5],
    background: Background,
    draft: Option<Page>,
    selected: usize,
    message: String,
}
#[derive(Clone, Copy)]
struct Layout {
    tab: usize,
    cards: [Card; 5],
}
const TINTS: [(&str, [u8; 3]); 5] = [
    ("Neutral", [0, 0, 0]),
    ("Silver", [152, 158, 165]),
    ("Jade", [30, 140, 118]),
    ("Iris", [130, 102, 192]),
    ("Amber", [178, 105, 49]),
];
const PAPERS: [&str; 4] = ["Graphite", "Glacier", "Orchid", "Ember"];
fn regions(tab: usize, dx: f32, dy: f32) -> Vec<(&'static str, Rect)> {
    let g = dy - (dy * 0.35).min(90.);
    let right = 916. + dx;
    match tab {
        0 => vec![
            ("Latest clip", rect(24., 86., 872. + dx, 460. + g)),
            ("Instant replay", rect(right, 86., 460., 460. + g)),
            (
                "Recent clips",
                rect(24., 562. + g, 1352. + dx, 218. + dy - g),
            ),
        ],
        1 => vec![
            ("Search & folders", rect(24., 86., 1352. + dx, 108.)),
            ("Clip grid", rect(24., 205., 1354. + dx, 584. + dy)),
        ],
        2 => vec![
            ("Preview", rect(24., 86., 872. + dx, 495. + dy)),
            ("Recording", rect(right, 86., 460., 252.)),
            ("Instant replay", rect(right, 354., 460., 274. + dy * 0.6)),
            (
                "Storage",
                rect(right, 646. + dy * 0.6, 460., 134. + dy * 0.4),
            ),
            ("Audio & shortcuts", rect(24., 595. + dy, 872. + dx, 185.)),
        ],
        3 => vec![
            ("Viewer", rect(24., 86., 872. + dx, 489. + dy)),
            ("Timeline", rect(24., 594. + dy, 872. + dx, 186.)),
            ("Studio tools", rect(right, 86., 460., 694. + dy)),
        ],
        _ => vec![
            ("Preview", rect(24., 86., 872. + dx, 495. + dy)),
            ("Camera placement", rect(24., 599. + dy, 872. + dx, 181.)),
            ("Live setup", rect(right, 86., 460., 694. + dy)),
        ],
    }
}
fn area(dx: f32, dy: f32) -> Rect {
    rect(24., 86., 1354. + dx, 703. + dy)
}
impl Card {
    fn bounds(self, src: Rect, area: Rect) -> Rect {
        let size = src.size()
            * (self.scale as f32 / 100.)
                .min(area.width() / src.width())
                .min(area.height() / src.height());
        let free = (area.size() - size).max(Vec2::ZERO);
        let pos = if let Some([x, y]) = self.anchor {
            area.min + free * vec2(x, y)
        } else {
            (src.center() - size * 0.5).clamp(area.min, area.min + free)
        };
        Rect::from_min_size(pos, size)
    }
    fn color(self) -> Color32 {
        let [r, g, b] = TINTS[self.tint as usize].1;
        Color32::from_rgba_unmultiplied(r, g, b, if self.tint == 0 { 0 } else { 48 })
    }
}
fn conflict(cards: &[Card; 5], regions: &[(&str, Rect)], area: Rect) -> bool {
    regions.iter().enumerate().any(|(i, (_, r))| {
        !cards[i].hidden
            && regions[..i].iter().enumerate().any(|(j, (_, s))| {
                !cards[j].hidden
                    && cards[i]
                        .bounds(*r, area)
                        .expand(2.)
                        .intersects(cards[j].bounds(*s, area))
            })
    })
}
pub fn section(ui: &mut Ui, index: usize) -> Ui {
    let layout = ui
        .ctx()
        .data(|d| d.get_temp::<Layout>(Id::new("page-layout")));
    let mut builder = UiBuilder::new()
        .id_salt(("section", index))
        .max_rect(ui.max_rect());
    let Some(layout) = layout else {
        return ui.new_child(builder);
    };
    let (dx, dy) = extra(ui);
    let regions = regions(layout.tab, dx, dy);
    let Some(&(_, src)) = regions.get(index) else {
        return ui.new_child(builder);
    };
    let card = layout.cards[index];
    if card == Card::default() {
        return ui.new_child(builder);
    }
    let canvas = area(dx, dy);
    let dst = card.bounds(src, canvas);
    let layer = LayerId::new(Order::Middle, Id::new(("widget", layout.tab, index)));
    let base = ui
        .ctx()
        .layer_transform_to_global(ui.layer_id())
        .unwrap_or_default();
    let scale = dst.width() / src.width();
    let local = emath::TSTransform::new(dst.min.to_vec2() - src.min.to_vec2() * scale, scale);
    ui.ctx().set_transform_layer(layer, base * local);
    ui.ctx().set_sublayer(ui.layer_id(), layer);
    builder = builder.layer_id(layer);
    let mut child = ui.new_child(builder);
    child.set_clip_rect(src.expand(5.));
    if card.hidden {
        child.set_invisible();
    }
    glass::set_finish(&child, card.color(), card.frost);
    if !card.hidden && layout.tab == 1 {
        panel(&child, src.expand(3.));
    }
    child
}
impl Workspace {
    pub fn load() -> Self {
        let mut state = Self::default();
        #[cfg(windows)]
        {
            state.background = Background::load();
        }
        #[cfg(windows)]
        if let Some(pages) = library::read::<[Page; 5]>(&library::settings().join("workspace.json"))
        {
            for (dst, src) in state.pages.iter_mut().zip(pages) {
                if src.cards.iter().all(|c| {
                    c.frost < 3
                        && (c.tint as usize) < TINTS.len()
                        && (55..=150).contains(&c.scale)
                        && c.anchor
                            .is_none_or(|a| a.iter().all(|v| (0.0..=1.0).contains(v)))
                }) {
                    *dst = src;
                }
            }
        }
        state
    }
    /// Review renders can select a built-in background without saved settings.
    pub fn review() -> Self {
        let mut state = Self::default();
        if let Ok(name) = std::env::var("VESPER_REVIEW_PAPER") {
            if let Some(i) = PAPERS.iter().position(|p| *p == name) {
                state.background.palette = i as u8;
            } else {
                state.background.picture = Some(name.into());
            }
        }
        // One finish per page: Clear Capture, Smoked Studio, Jade Live.
        if std::env::var_os("VESPER_REVIEW_FINISHES").is_some() {
            state.pages[2].cards.iter_mut().for_each(|c| c.frost = 0);
            state.pages[3].cards.iter_mut().for_each(|c| c.frost = 2);
            state.pages[4].cards.iter_mut().for_each(|c| c.tint = 2);
        }
        state
    }
    pub fn editing(&self) -> bool {
        self.draft.is_some()
    }
    pub fn cancel(&mut self) {
        self.draft = None;
        self.message.clear();
    }
    pub fn begin(&mut self, tab: usize) {
        self.selected = 0;
        self.draft = Some(self.pages[tab].clone());
        self.message.clear();
    }
    pub fn paper(&self, ui: &Ui) {
        let b = &self.background;
        glass::background(ui, b.palette, b.picture.as_deref(), b.dim);
    }
    /// The Settings row for the shared background. Choices apply at once.
    /// Returns a message if the picker or the save fails.
    pub fn background_row(
        &mut self,
        ui: &mut Ui,
        y: f32,
        owner: usize,
        save: bool,
    ) -> Option<&'static str> {
        let mut next = self.background.clone();
        let mut error = None;
        for (i, name) in PAPERS.iter().enumerate() {
            let lit = next.picture.is_none() && next.palette as usize == i;
            if button(ui, rect(211. + i as f32 * 128., y, 120., 40.), *name, lit) {
                next.palette = i as u8;
                next.picture = None;
            }
        }
        if button(
            ui,
            rect(723., y, 150., 40.),
            "Picture…",
            next.picture.is_some(),
        ) {
            #[cfg(windows)]
            match player::pick(owner, 2) {
                Ok(Some(path)) => next.picture = Some(path),
                Err(()) => error = Some("Picture picker unavailable"),
                _ => {}
            }
        }
        if button(
            ui,
            rect(881., y, 150., 40.),
            format!("Dim   {}%    ›", [38, 50, 64, 78][next.dim as usize]),
            false,
        ) {
            next.dim = (next.dim + 1) % 4;
        }
        if next != self.background {
            self.background = next;
            #[cfg(windows)]
            if save
                && library::store(
                    &library::settings().join("background.json"),
                    &self.background,
                )
                .is_err()
            {
                error = Some("Background applies to this session only");
            }
            ui.ctx().request_repaint();
        }
        #[cfg(not(windows))]
        let _ = (owner, save);
        error
    }
    pub fn picture_hint(&self, ctx: &Context) -> &'static str {
        if self.background.picture.is_some() {
            glass::picture_status(ctx)
        } else {
            ""
        }
    }
    pub fn prepare(&self, ui: &Ui, tab: usize, enabled: bool) {
        let (dx, dy) = extra(ui);
        let mut cards = self.pages[tab].cards;
        // A new window aspect can make a custom arrangement collide. Keep
        // all controls reachable until the original proportions return.
        if conflict(&cards, &regions(tab, dx, dy), area(dx, dy)) {
            for c in &mut cards {
                c.anchor = None;
                c.scale = c.scale.min(100);
            }
        }
        ui.ctx().data_mut(|d| {
            let key = Id::new("page-layout");
            if enabled {
                d.insert_temp(key, Layout { tab, cards });
            } else {
                d.remove::<Layout>(key);
            }
        });
    }
    pub fn editor(&mut self, ui: &mut Ui, tab: usize) {
        let (dx, dy) = extra(ui);
        let regions = regions(tab, dx, dy);
        let canvas = area(dx, dy);
        let page = self.draft.as_mut().unwrap();
        let right = 1376. + dx;
        text(
            ui,
            32.,
            120.,
            format!("Customise  /  {}", TABS[tab]),
            27.,
            WHITE,
        );
        if button(ui, rect(right - 440., 98., 136., 44.), "Reset tab", false) {
            *page = Page::default();
            self.message.clear();
        }
        if button(ui, rect(right - 294., 98., 136., 44.), "Cancel", false) {
            self.cancel();
            return;
        }
        let save = button(ui, rect(right - 148., 98., 148., 44.), "Save layout", true);
        let box_area = rect(24., 170., 924. + dx, 535. + dy);
        let factor = (box_area.width() / canvas.width()).min(box_area.height() / canvas.height());
        let preview = Rect::from_center_size(box_area.center(), canvas.size() * factor);
        ui.painter().rect_stroke(
            preview.expand(6.),
            18,
            Stroke::new(1_f32, Color32::from_white_alpha(80)),
            StrokeKind::Outside,
        );
        for (i, (name, src)) in regions.iter().enumerate() {
            let card = &mut page.cards[i];
            if card.hidden {
                continue;
            }
            let dst = card.bounds(*src, canvas);
            let r = Rect::from_min_size(
                preview.min + (dst.min - canvas.min) * factor,
                dst.size() * factor,
            );
            let res = ui
                .interact(r, ui.id().with(("move", i)), Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::Grab);
            if res.clicked() || res.drag_started() {
                self.selected = i;
            }
            if res.dragged() {
                let free = (canvas.size() - dst.size()).max(Vec2::splat(0.01));
                let pos = (dst.min - canvas.min + res.drag_delta() / factor) / free;
                card.anchor = Some([pos.x.clamp(0., 1.), pos.y.clamp(0., 1.)]);
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            }
            glass::set_finish(ui, card.color(), card.frost);
            panel(ui, r);
            glass::set_finish(ui, Color32::TRANSPARENT, 1);
            if self.selected == i {
                ui.painter()
                    .rect_stroke(r, 20, Stroke::new(2_f32, WHITE), StrokeKind::Inside);
            }
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                *name,
                FontId::proportional(19.),
                WHITE,
            );
        }
        let x = 1000. + dx;
        panel(ui, rect(x - 24., 163., 400., 362.));
        text(ui, x, 199., "Widget", 22., WHITE);
        let i = self.selected;
        if button(
            ui,
            rect(x, 224., 352., 42.),
            format!("{}    ›", regions[i].0),
            false,
        ) {
            self.selected = (i + 1) % regions.len();
        }
        let c = &mut page.cards[self.selected];
        if button(
            ui,
            rect(x, 279., 164., 42.),
            if c.hidden {
                "Show widget"
            } else {
                "Hide widget"
            },
            false,
        ) {
            c.hidden = !c.hidden;
        }
        if button(ui, rect(x + 175., 279., 177., 42.), "Reset widget", false) {
            *c = Card::default();
        }
        if button(ui, rect(x, 334., 58., 42.), "−", false) {
            c.scale = c.scale.saturating_sub(5).max(55);
        }
        text(
            ui,
            x + 101.,
            355.,
            format!("Size   {}%", c.scale),
            19.,
            WHITE,
        );
        if button(ui, rect(x + 294., 334., 58., 42.), "+", false) {
            let src = regions[self.selected].1;
            let max_size = (canvas.width() / src.width())
                .min(canvas.height() / src.height())
                .min(1.5);
            c.scale = (c.scale + 5).min((max_size * 100.).floor() as u8);
        }
        if button(
            ui,
            rect(x, 389., 168., 42.),
            TINTS[c.tint as usize].0,
            false,
        ) {
            c.tint = (c.tint + 1) % 5;
        }
        if button(
            ui,
            rect(x + 180., 389., 172., 42.),
            ["Clear", "Frosted", "Smoked"][c.frost as usize],
            false,
        ) {
            c.frost = (c.frost + 1) % 3;
        }
        text(
            ui,
            x,
            465.,
            "The background is shared by every tab.",
            17.,
            MUTED,
        );
        text(ui, x, 489., "Change it in Settings.", 17., MUTED);
        let error = if conflict(&page.cards, &regions, canvas) {
            "Separate overlapping widgets before saving."
        } else if page.cards[..regions.len()].iter().all(|c| c.hidden) {
            "Show at least one widget."
        } else {
            ""
        };
        let hint = if !error.is_empty() {
            error
        } else if self.message.is_empty() {
            "Drag widgets to move them. Cycle the widget name to restore hidden sections."
        } else {
            &self.message
        };
        text(
            ui,
            32.,
            750. + dy,
            hint,
            18.,
            if error.is_empty() {
                WHITE
            } else {
                Color32::LIGHT_RED
            },
        );
        if save && error.is_empty() {
            let mut pages = self.pages.clone();
            pages[tab] = page.clone();
            #[cfg(windows)]
            if library::store(&library::settings().join("workspace.json"), &pages).is_err() {
                self.message = "Unable to save this layout.".into();
                return;
            }
            self.pages = pages;
            self.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tab_backgrounds_become_one_and_layouts_survive() {
        let old = r#"[{"cards":[C,C,C,C,C],"palette":0,"picture":null,"dim":0},
            {"cards":[C,C,C,C,C],"palette":9,"picture":null,"dim":0},
            {"cards":[C,C,C,C,C],"palette":2,"picture":null,"dim":1},
            {"cards":[C,C,C,C,C],"palette":1,"picture":null,"dim":0},
            {"cards":[C,C,C,C,C],"palette":0,"picture":null,"dim":0}]"#
            .replace(
                'C',
                r#"{"anchor":null,"scale":80,"hidden":false,"tint":1,"frost":2}"#,
            );
        let found = Background::from_tabs(serde_json::from_str(&old).unwrap()).unwrap();
        assert!(found.palette == 2 && found.dim == 1);
        let pages: [Page; 5] = serde_json::from_str(&old).unwrap();
        assert!(pages[4].cards[4].scale == 80 && pages[4].cards[4].frost == 2);
        assert!(Background::from_tabs(vec![Background::default(); 5]).is_none());
    }
}
