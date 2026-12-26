use super::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Card {
    anchor: Option<[f32; 2]>,
    /// Percent. Dragging a corner gives fractions, so motion stays smooth.
    scale: f32,
    hidden: bool,
    tint: u8,
    frost: u8,
}
impl Default for Card {
    fn default() -> Self {
        Self {
            anchor: None,
            scale: 100.,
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
    pub desk: bool,
    pages: [Page; 5],
    background: Background,
    draft: Option<Page>,
    selected: usize,
    /// The fixed corner of a resize, and the pointer's offset from the other.
    pinned: Option<(Pos2, Vec2)>,
    message: String,
}
#[derive(Clone, Copy)]
struct Layout {
    tab: usize,
    desk: bool,
    cards: [Card; 5],
}
const TINTS: [(&str, [u8; 3]); 5] = [
    ("Neutral", [0, 0, 0]),
    ("Silver", [152, 158, 165]),
    ("Jade", [30, 140, 118]),
    ("Iris", [130, 102, 192]),
    ("Amber", [178, 105, 49]),
];
const SMALLEST: f32 = 55.;
const LARGEST: f32 = 150.;
const CORNERS: [Vec2; 4] = [vec2(-1., -1.), vec2(1., -1.), vec2(1., 1.), vec2(-1., 1.)];
use paper::NAMES as PAPERS;
/// Whether the window is so upright that the picture of a page gets its whole
/// width, with everything else below. The controls keep the size they have
/// beside it in a wide window.
pub fn upright(dx: f32, dy: f32) -> bool {
    dy >= 710. && 860. + dy > 1400. + dx
}
/// The height of that picture, with a title above it.
fn stage(dx: f32, dy: f32) -> f32 {
    ((1294. + dx) * 9. / 16. + 92.).min(694. + dy - 710.)
}
/// Latest clip, Instant replay and Recent clips on Home.
pub fn home(dx: f32, dy: f32) -> [Rect; 3] {
    let wide = 1352. + dx;
    if upright(dx, dy) {
        let hero = (wide * 9. / 16.).min(694. + dy - 500.);
        let below = 86. + hero + 16.;
        return [
            rect(24., 86., wide, hero),
            rect(24., below, wide, 186.),
            rect(24., below + 202., wide, 578. + dy - below),
        ];
    }
    let g = dy - (dy * 0.35).min(90.);
    [
        rect(24., 86., 872. + dx, 460. + g),
        rect(916. + dx, 86., 460., 460. + g),
        rect(24., 562. + g, wide, 218. + dy - g),
    ]
}
/// The size a section draws itself for, and how far down it then goes.
fn share(tab: usize, index: usize, dx: f32, dy: f32) -> (f32, f32, f32) {
    if !matches!(tab, 2 | 4) || !upright(dx, dy) {
        return (dx, dy, 0.);
    }
    let tall = stage(dx, dy);
    match (tab, index) {
        (_, 0) => (dx + 480., tall - 495., 0.),
        // These two start at the bottom of the page, not at its top.
        (2, 4) => (dx, 0., tall + 16. - 509.),
        (4, 1) => (dx, 0., tall + 16. - 513.),
        _ => (dx, 0., tall + 16.),
    }
}
/// What a section has to use instead of the page's own `extra`.
pub fn room(ui: &Ui, index: usize) -> (f32, f32) {
    let (dx, dy) = extra(ui);
    let tab = ui.ctx().data(|d| d.get_temp::<usize>(Id::new("page-tab")));
    let (dx, dy, _) = share(tab.unwrap_or(0), index, dx, dy);
    (dx, dy)
}
/// Where the sections of a page are.
fn regions(tab: usize, desk: bool, dx: f32, dy: f32) -> Vec<(&'static str, Rect)> {
    let count = sources(tab, desk, dx, dy).len();
    (0..count)
        .map(|i| {
            let (dx, dy, down) = share(tab, i, dx, dy);
            let (name, src) = sources(tab, desk, dx, dy)[i];
            (name, src.translate(vec2(0., down)))
        })
        .collect()
}
/// Where the sections of a page draw themselves in a window of this size.
/// `desk` selects the working Studio instead of the demo page.
fn sources(tab: usize, desk: bool, dx: f32, dy: f32) -> Vec<(&'static str, Rect)> {
    let right = 916. + dx;
    match tab {
        0 => {
            let [latest, replay, recent] = home(dx, dy);
            vec![
                ("Latest clip", latest),
                ("Instant replay", replay),
                ("Recent clips", recent),
            ]
        }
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
        3 if desk => vec![
            ("Viewer", rect(24., 86., 872. + dx, 400. + dy)),
            ("Timeline", rect(24., 502. + dy, 1352. + dx, 284.)),
            ("Sound & export", rect(right, 86., 460., 400. + dy)),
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
            * (self.scale / 100.)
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
    /// Resize from one corner while the opposite one stays at `fixed`.
    /// `toward` holds the signs of the dragged corner.
    fn stretch(&mut self, src: Rect, area: Rect, fixed: Pos2, toward: Vec2, pointer: Pos2) {
        let diagonal = src.size() * toward;
        let wanted = (pointer - fixed).dot(diagonal) / diagonal.length_sq();
        let far = pos2(
            if toward.x > 0. {
                area.right()
            } else {
                area.left()
            },
            if toward.y > 0. {
                area.bottom()
            } else {
                area.top()
            },
        );
        let room = ((far - fixed) / diagonal).min_elem();
        let scale = wanted.clamp(
            SMALLEST / 100.,
            (LARGEST / 100.).min(room).max(SMALLEST / 100.),
        );
        let size = src.size() * scale;
        let min = fixed.min(fixed + size * toward);
        let free = area.size() - size;
        let part = |offset: f32, free: f32| {
            if free > 0.01 {
                (offset / free).clamp(0., 1.)
            } else {
                0.
            }
        };
        self.scale = scale * 100.;
        self.anchor = Some([
            part(min.x - area.min.x, free.x),
            part(min.y - area.min.y, free.y),
        ]);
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
/// Give this page's sections other places. Refuses when the user has arranged
/// them, because their own layout wins.
#[cfg(windows)]
pub fn arrange(ctx: &Context, places: Option<[Rect; 3]>) -> bool {
    ctx.data_mut(|d| {
        let key = Id::new("page-places");
        d.remove::<[Rect; 3]>(key);
        let free = d
            .get_temp::<Layout>(Id::new("page-layout"))
            .is_none_or(|l| {
                l.cards
                    .iter()
                    .all(|c| c.anchor.is_none() && c.scale == 100. && !c.hidden)
            });
        if let Some(places) = places.filter(|_| free) {
            d.insert_temp(key, places);
        }
        free
    })
}
/// Where a section of the open page is, also after it was moved.
pub fn place(ctx: &Context, index: usize, dx: f32, dy: f32) -> Option<Rect> {
    let layout = ctx.data(|d| d.get_temp::<Layout>(Id::new("page-layout")))?;
    let src = regions(layout.tab, layout.desk, dx, dy).get(index)?.1;
    let card = layout.cards[index];
    (!card.hidden).then(|| card.bounds(src, area(dx, dy)))
}
pub fn section(ui: &mut Ui, index: usize) -> Ui {
    let layout = ui
        .ctx()
        .data(|d| d.get_temp::<Layout>(Id::new("page-layout")));
    let mut builder = UiBuilder::new()
        .id_salt(("section", index))
        .max_rect(ui.max_rect());
    let (dx, dy) = extra(ui);
    let tab = ui.ctx().data(|d| d.get_temp::<usize>(Id::new("page-tab")));
    // While something covers the page it has no arrangement of its own, but
    // its sections still go where an upright window wants them.
    let layout = layout.unwrap_or(Layout {
        tab: tab.unwrap_or(0),
        desk: true,
        cards: Default::default(),
    });
    let regions = regions(layout.tab, layout.desk, dx, dy);
    let Some(&(_, src)) = regions.get(index) else {
        return ui.new_child(builder);
    };
    let down = share(layout.tab, index, dx, dy).2;
    let card = layout.cards[index];
    let canvas = area(dx, dy);
    let places = ui
        .ctx()
        .data(|d| d.get_temp::<[Rect; 3]>(Id::new("page-places")))
        .filter(|_| layout.tab == 3 && layout.desk);
    let src = places.and_then(|p| p.get(index).copied()).unwrap_or(src);
    let dst = if places.is_some() {
        src
    } else {
        card.bounds(src, canvas)
    };
    let mut src = src.translate(vec2(0., -down));
    if places.is_some() && index == 2 {
        // Studio's tools draw themselves from the top of the page, also when
        // they are shown below the timeline.
        src = src.translate(vec2(0., 86. - src.top()));
    }
    if card == Card::default() && src == dst {
        return ui.new_child(builder);
    }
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
                        && (SMALLEST..=LARGEST).contains(&c.scale)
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
        self.pinned = None;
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
    /// The backgrounds to choose from. Choices apply at once.
    /// Returns a message if the picker or the save fails, and the lower edge.
    pub fn papers(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        owner: usize,
        save: bool,
    ) -> (Option<&'static str>, f32) {
        const COLUMNS: usize = 5;
        const GAP: f32 = 12.;
        let mut next = self.background.clone();
        let mut error = None;
        let width = (area.width() - GAP * (COLUMNS as f32 - 1.)) / COLUMNS as f32;
        let height = (width * 0.44).min(104.);
        let place = |i: usize| {
            rect(
                area.left() + (i % COLUMNS) as f32 * (width + GAP),
                area.top() + (i / COLUMNS) as f32 * (height + GAP),
                width,
                height,
            )
        };
        for i in 0..=PAPERS.len() {
            let name = PAPERS.get(i).copied().unwrap_or("Your picture…");
            let r = place(i);
            let hit = interaction(ui, r, name);
            let lit = match PAPERS.get(i) {
                Some(_) => next.picture.is_none() && next.palette as usize == i,
                None => next.picture.is_some(),
            };
            let on = tween(ui, hit.id.with("on"), lit);
            let hover = tween(ui, hit.id.with("hover"), hit.hovered() || hit.has_focus());
            let r = r.expand(1.6 * hover);
            if i < PAPERS.len() {
                paper::sample(ui, i, r, 14);
            } else {
                surface(ui, r, 14, Surface::Well);
            }
            let p = ui.painter();
            let label = p.layout_no_wrap(name.into(), FontId::proportional(14.5), WHITE);
            let tag = Rect::from_min_size(
                r.left_bottom() + vec2(8., -32.),
                vec2(label.size().x + 20., 24.),
            );
            p.rect_filled(tag, 12, Color32::from_black_alpha(150));
            p.galley(
                tag.min + vec2(10., 12. - label.size().y * 0.5),
                label,
                WHITE,
            );
            let edge = Color32::from_white_alpha((36. + 60. * hover + 159. * on) as u8);
            p.rect_stroke(r, 14, Stroke::new(1. + 1.2 * on, edge), StrokeKind::Inside);
            if hit.clicked() {
                if i < PAPERS.len() {
                    next.palette = i as u8;
                    next.picture = None;
                } else {
                    match player::pick(owner, 2) {
                        Ok(Some(path)) => next.picture = Some(path),
                        Err(()) => error = Some("Picture picker unavailable"),
                        _ => {}
                    }
                }
            }
        }
        let error = error.or(self.set_background(ui.ctx(), next, save));
        (error, place(PAPERS.len()).bottom())
    }
    fn set_background(
        &mut self,
        ctx: &Context,
        next: Background,
        save: bool,
    ) -> Option<&'static str> {
        if next == self.background {
            return None;
        }
        self.background = next;
        ctx.request_repaint();
        let file = library::settings().join("background.json");
        (save && library::store(&file, &self.background).is_err())
            .then_some("Background applies to this session only")
    }
    pub fn dim(&self) -> u8 {
        self.background.dim
    }
    pub fn set_dim(&mut self, ctx: &Context, dim: u8, save: bool) -> Option<&'static str> {
        let next = Background {
            dim,
            ..self.background.clone()
        };
        self.set_background(ctx, next, save)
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
        if conflict(&cards, &regions(tab, self.desk, dx, dy), area(dx, dy)) {
            for c in &mut cards {
                c.anchor = None;
                c.scale = c.scale.min(100.);
            }
        }
        ui.ctx().data_mut(|d| {
            d.insert_temp(Id::new("page-tab"), tab);
            let key = Id::new("page-layout");
            if enabled {
                d.insert_temp(
                    key,
                    Layout {
                        tab,
                        desk: self.desk,
                        cards,
                    },
                );
            } else {
                d.remove::<Layout>(key);
            }
        });
    }
    pub fn editor(&mut self, ui: &mut Ui, tab: usize) {
        let (dx, dy) = extra(ui);
        let regions = regions(tab, self.desk, dx, dy);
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
        let shown = |dst: Rect| {
            Rect::from_min_size(
                preview.min + (dst.min - canvas.min) * factor,
                dst.size() * factor,
            )
        };
        for (i, (name, src)) in regions.iter().enumerate() {
            let card = &mut page.cards[i];
            if card.hidden {
                continue;
            }
            let dst = card.bounds(*src, canvas);
            let r = shown(dst);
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
        // Corners come after every body, so a neighbour never takes the grab.
        for (i, (_, src)) in regions.iter().enumerate() {
            let card = &mut page.cards[i];
            if card.hidden {
                continue;
            }
            for (k, toward) in CORNERS.into_iter().enumerate() {
                let dst = card.bounds(*src, canvas);
                let corner = shown(dst).center() + shown(dst).size() * 0.5 * toward;
                // Reach mostly inwards, where a neighbour's corner is not.
                let grab = Rect::from_center_size(corner - toward * 9., Vec2::splat(30.));
                let res = ui
                    .interact(grab, ui.id().with(("resize", i, k)), Sense::drag())
                    .on_hover_cursor(if k % 2 == 0 {
                        CursorIcon::ResizeNwSe
                    } else {
                        CursorIcon::ResizeNeSw
                    });
                if let Some(pos) = res.interact_pointer_pos() {
                    let pointer = canvas.min + (pos - preview.min) / factor;
                    if res.drag_started() {
                        self.selected = i;
                        let half = dst.size() * 0.5 * toward;
                        self.pinned = Some((dst.center() - half, pointer - (dst.center() + half)));
                    }
                    if res.dragged()
                        && let Some((fixed, offset)) = self.pinned
                    {
                        card.stretch(*src, canvas, fixed, toward, pointer - offset);
                    }
                }
                if res.drag_stopped() {
                    self.pinned = None;
                }
                let active = res.dragged() || res.hovered();
                if self.selected == i || active {
                    let r = shown(card.bounds(*src, canvas));
                    let at = r.center() + (r.size() * 0.5 - Vec2::splat(7.)) * toward;
                    let radius = 5. + 2. * tween(ui, res.id.with("grow"), active);
                    ui.painter().circle(
                        at,
                        radius,
                        WHITE,
                        Stroke::new(1.5_f32, Color32::from_black_alpha(120)),
                    );
                }
                if res.dragged() {
                    let r = shown(card.bounds(*src, canvas));
                    ui.painter().text(
                        r.center() + vec2(0., 26.),
                        Align2::CENTER_CENTER,
                        format!("{:.0}%", card.scale),
                        FontId::proportional(17.),
                        MUTED,
                    );
                }
            }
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
            c.scale = (((c.scale / 5.).ceil() - 1.) * 5.).max(SMALLEST);
        }
        text(
            ui,
            x + 101.,
            355.,
            format!("Size   {:.0}%", c.scale),
            19.,
            WHITE,
        );
        if button(ui, rect(x + 294., 334., 58., 42.), "+", false) {
            let src = regions[self.selected].1;
            let max_size = (canvas.width() / src.width())
                .min(canvas.height() / src.height())
                .min(LARGEST / 100.);
            c.scale = (((c.scale / 5.).floor() + 1.) * 5.).min((max_size * 100.).floor());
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
            "Drag a widget to move it, or a corner to resize it. Cycle the widget name to restore hidden sections."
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
            {"cards":[C,C,C,C,C],"palette":99,"picture":null,"dim":0},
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
        assert!(pages[4].cards[4].scale == 80. && pages[4].cards[4].frost == 2);
        assert!(Background::from_tabs(vec![Background::default(); 5]).is_none());
    }
    #[test]
    fn corners_resize_smoothly_around_a_fixed_point() {
        let canvas = area(0., 0.);
        let src = regions(0, false, 0., 0.)[0].1;
        for toward in CORNERS {
            let mut card = Card {
                scale: 70.,
                anchor: Some([0.4, 0.6]),
                ..Default::default()
            };
            let start = card.bounds(src, canvas);
            let half = start.size() * 0.5 * toward;
            let (fixed, corner) = (start.center() - half, start.center() + half);
            let mut last = start.width();
            for step in 1..=200 {
                let pointer = corner + src.size().normalized() * toward * step as f32 * 0.25;
                card.stretch(src, canvas, fixed, toward, pointer);
                let now = card.bounds(src, canvas);
                // No jumps, and the opposite corner never drifts.
                let grown = now.width() - last;
                assert!((0.0..0.4).contains(&grown), "{grown}");
                let still = now.center() - now.size() * 0.5 * toward;
                assert!(still.distance(fixed) < 0.05);
                last = now.width();
            }
            assert!(card.scale > 73.);
            for far in [-9000., 9000.] {
                card.stretch(src, canvas, fixed, toward, corner + toward * far);
                assert!((SMALLEST..=LARGEST).contains(&card.scale));
                assert!(canvas.expand(0.1).contains_rect(card.bounds(src, canvas)));
            }
        }
    }
    #[test]
    fn dragging_a_corner_in_the_editor_resizes_that_widget() {
        let ctx = Context::default();
        let mut space = Workspace::default();
        space.begin(0);
        let mut run = |events: Vec<Event>| {
            let input = RawInput {
                screen_rect: Some(rect(0., 0., 1400., 802.)),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ctx, |ui| space.editor(ui, 0));
            });
            space.draft.as_ref().unwrap().cards
        };
        // The replay widget's lower left corner in the scaled preview.
        let canvas = area(0., 0.);
        let factor = (924. / canvas.width()).min(535. / canvas.height());
        let preview =
            Rect::from_center_size(rect(24., 170., 924., 535.).center(), canvas.size() * factor);
        let corner =
            preview.min + (regions(0, false, 0., 0.)[1].1.left_bottom() - canvas.min) * factor;
        let start = corner + vec2(8., -8.);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        run(vec![Event::PointerMoved(start)]);
        run(vec![Event::PointerMoved(start)]);
        run(vec![button(start, true)]);
        let mut cards = run(vec![Event::PointerMoved(start + vec2(20., -20.))]);
        for i in 0..30 {
            let next = run(vec![Event::PointerMoved(
                start + vec2(20. + i as f32, -20. - i as f32),
            )]);
            assert!(next[1].scale <= cards[1].scale);
            cards = next;
        }
        run(vec![button(start + vec2(49., -49.), false)]);
        assert!((60.0..95.).contains(&cards[1].scale), "{}", cards[1].scale);
        assert!(cards[1].scale.fract() != 0.);
        assert!(cards[0] == Card::default() && cards[2] == Card::default());
    }
}

#[cfg(test)]
mod upright_tests {
    use super::*;

    #[test]
    fn every_page_fits_an_upright_window_without_overlap() {
        for (dx, dy) in [
            (0., 0.),
            (600., 0.),
            (0., 700.),
            (0., 720.),
            (0., 1629.),
            (467., 2458.),
        ] {
            for tab in 0..5 {
                let page = area(dx, dy).expand(0.1);
                let all = regions(tab, true, dx, dy);
                for (i, (name, r)) in all.iter().enumerate() {
                    assert!(page.contains_rect(*r), "{name} {dx} {dy} {r:?}");
                    assert!(r.width() > 300. && r.height() > 100., "{name} {r:?}");
                    for (other, s) in &all[..i] {
                        assert!(!r.shrink(1.).intersects(*s), "{name} {other} {dx} {dy}");
                    }
                }
            }
        }
        // The picture gets the whole width.
        for tab in [0, 2, 4] {
            assert!(regions(tab, true, 0., 1629.)[0].1.width() >= 1352.);
        }
    }
}
