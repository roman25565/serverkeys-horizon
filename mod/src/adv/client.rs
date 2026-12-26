//! The client half: the tree from the server, the player's progress from the game, and the
//! screen that stands in for the game's advancements screen.
//!
//! It looks like the game's own: the same window (stretched to the whole screen), tabs, tiled
//! background, frames, lines and hover box. On top of that the wheel zooms about the pointer
//! (10% to 100%, the game's own size), a drag moves the map, 0 (or the button) fits the whole tab, Tab / Page Up /
//! Page Down change tabs, and the field in the corner searches every tab (the rest dims, Enter
//! goes to the next match). All labels are Ukrainian.

use super::tree::{self, Entry, Frame, Layout};
use mod_api::*;
use mod_api::text::TextStyle;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::MOD_ID;

/// A line of styled text to draw. A macro, because `cargo horizon-mod fits` takes the variant's
/// name for the type `text::Text`.
macro_rules! gui_text {
    ($text:expr, $x:expr, $y:expr, $color:expr, $shadow:expr) => {
        mod_api::GuiDraw::Text { text: $text, x: $x, y: $y, color: $color, shadow: $shadow }
    };
}

/// How often a client without the tree asks for it, and one with it checks for a `/reload`.
const ASK_EVERY: Duration = Duration::from_secs(10);
const CHECK_EVERY: Duration = Duration::from_secs(60);
/// How often the open screen reads the progress again.
const PROGRESS_EVERY: Duration = Duration::from_millis(500);

/// Grid of the game's screen: a column every 28 pixels, a row every 27, frames 26 square.
const COL: f32 = 28.0;
const ROW: f32 = 27.0;
const FRAME: f32 = 26.0;
const ZOOM_MIN: f32 = 0.1;
const ZOOM_MAX: f32 = 1.0;

/// The window's borders in `gui/advancements/window` (252 x 140 on a 256 sheet).
const WINDOW: &str = "gui/advancements/window";
const EDGE: f32 = 9.0;
const HEAD: f32 = 18.0;

const TAB_ORDER: [&str; 5] =
    ["minecraft:story/root", "minecraft:nether/root", "minecraft:end/root", "minecraft:adventure/root", "minecraft:husbandry/root"];

const DONE: &str = "Готово";
const FIT: &str = "Усе дерево";
const SEARCH: &str = "Пошук…";

#[derive(Clone, Debug)]
struct Prog {
    done: bool,
    /// Requirements met, of all, as the game counts them.
    got: usize,
    total: usize,
}

#[derive(Clone, Copy, Debug)]
struct View {
    /// The map point (in grid pixels at 100%) at the middle of the map area.
    cx: f32,
    cy: f32,
    zoom: f32,
}

#[derive(Default)]
struct Assembly {
    generation: u32,
    parts: Vec<Option<String>>,
}

#[derive(Default)]
pub struct State {
    asked_at: Option<Instant>,
    /// The generation of the tree we have (0: none).
    generation: u32,
    assembly: Assembly,
    entries: Vec<Entry>,
    /// Parsed texts and searchable titles, made on the screen's first frame after a tree.
    titles: Vec<Option<Text>>,
    descs: Vec<Option<Text>>,
    plain: Vec<String>,
    icons: Vec<Option<ItemKey>>,
    texts_ready: bool,
    progress: Vec<Option<Prog>>,
    progress_at: Option<Instant>,
    /// Tabs (root entries) in order, with their layouts, rebuilt when the shown set changes.
    tabs: Vec<usize>,
    layouts: HashMap<usize, Layout>,
    shown_key: Vec<bool>,
    tab: Option<String>,
    views: HashMap<String, View>,
    search: String,
    typing: bool,
    /// The last match Enter went to.
    hit_at: Option<usize>,
    dragging: bool,
    /// Close the screen at the next tick (the button).
    close: bool,
    /// How far the window is darkened under a hover box, and when that was last moved on.
    fade: f32,
    faded_at: Option<Instant>,
    hover: Option<HoverText>,
}

/// The hover box's texts, split into lines once per advancement.
struct HoverText {
    of: usize,
    total: usize,
    title: Vec<Text>,
    desc: Vec<Text>,
    width: f32,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

pub fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut s = STATE.lock().unwrap_or_else(|p| p.into_inner());
    f(s.get_or_insert_with(State::default))
}

pub fn clear() {
    *STATE.lock().unwrap_or_else(|p| p.into_inner()) = None;
}

/// A message on `serverkeys:adv_tree`.
pub fn receive(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else { return };
    let mut lines = text.lines();
    let Some((generation, part, parts)) = lines.next().and_then(tree::parse_header) else { return };
    with(|s| {
        if s.assembly.generation != generation || s.assembly.parts.len() != parts {
            s.assembly = Assembly { generation, parts: vec![None; parts] };
        }
        let body = text.split_once('\n').map_or("", |(_, b)| b);
        s.assembly.parts[part] = Some(body.to_owned());
        if s.assembly.parts.iter().all(Option::is_some) {
            let mut entries = Vec::new();
            for p in s.assembly.parts.iter().flatten() {
                entries.extend(p.lines().filter_map(tree::parse_line));
            }
            entries.truncate(20_000);
            let n = entries.len();
            s.entries = entries;
            s.generation = generation;
            s.assembly = Assembly::default();
            s.titles = vec![None; n];
            s.descs = vec![None; n];
            s.plain = vec![String::new(); n];
            s.icons = vec![None; n];
            s.texts_ready = false;
            s.progress = vec![None; n];
            s.progress_at = None;
            s.shown_key.clear();
            s.layouts.clear();
            s.tabs.clear();
        }
    });
}

/// Once a tick: ask the server for the tree (and, now and then, whether it changed).
pub fn tick(host: &mut dyn ClientHost) {
    let ask = with(|s| {
        let every = if s.generation == 0 { ASK_EVERY } else { CHECK_EVERY };
        if s.asked_at.is_none_or(|t| t.elapsed() >= every) {
            s.asked_at = Some(Instant::now());
            Some(s.generation)
        } else {
            None
        }
    });
    if let Some(g) = ask {
        let _ = host.send_payload_to_server(&PayloadId(super::ASK.to_owned()), PayloadBytes(format!("tree:{g}").into_bytes()));
    }
    if with(|s| std::mem::take(&mut s.close)) {
        host.mod_screen_close(MOD_ID);
    }
}

/// Whether the game's advancements screen should give way to ours.
pub fn take_over() -> bool {
    with(|s| {
        // The texts again at every opening: the player may have changed the language.
        s.texts_ready = false;
        s.progress_at = None;
        s.hover = None;
        !s.entries.is_empty()
    })
}

fn progress_of(p: &AdvancementProgress) -> Prog {
    Prog { done: p.done, got: p.completed_requirements as usize, total: p.requirements.len() }
}

/// Reads the progress (and with it what the game shows) and lays the tabs out again when that
/// changed.
fn refresh(host: &dyn ClientHost, s: &mut State) {
    if !s.texts_ready {
        for (i, e) in s.entries.iter().enumerate() {
            s.titles[i] = host.text_from_json(&e.title_json).ok().flatten();
            s.descs[i] = host.text_from_json(&e.desc_json).ok().flatten();
            // The search looks at the title and the description.
            let title = s.titles[i].as_ref().and_then(|t| host.text_string(t).ok()).unwrap_or_else(|| e.id.clone());
            let desc = s.descs[i].as_ref().and_then(|t| host.text_string(t).ok()).unwrap_or_default();
            s.plain[i] = format!("{title}\n{desc}").to_lowercase();
            s.icons[i] = Identifier::parse(&e.icon).ok().and_then(|id| host.item_key(&id));
        }
        s.texts_ready = true;
        s.hover = None;
    }
    if s.progress_at.is_some_and(|t| t.elapsed() < PROGRESS_EVERY) {
        return;
    }
    s.progress_at = Some(Instant::now());
    for (i, e) in s.entries.iter().enumerate() {
        s.progress[i] = Identifier::parse(&e.id).ok().and_then(|id| host.local_advancement_progress(&id)).map(|p| progress_of(&p));
    }
    // The game holds what it shows; a hidden one shows once done.
    let held: Vec<bool> = s
        .entries
        .iter()
        .zip(&s.progress)
        .map(|(e, p)| p.as_ref().is_some_and(|p| p.done || !e.hidden))
        .collect();
    let roots = tree::roots(&s.entries, &held);
    let shown: Vec<bool> = roots.iter().map(Option::is_some).collect();
    if shown != s.shown_key {
        let kids = tree::children(&s.entries, &shown);
        s.tabs = (0..s.entries.len()).filter(|&i| shown[i] && s.entries[i].parent.is_none()).collect();
        // The game's order: its own five first, then by id.
        s.tabs.sort_by_key(|&i| {
            let id = &s.entries[i].id;
            (TAB_ORDER.iter().position(|t| t == id).unwrap_or(TAB_ORDER.len()), id.clone())
        });
        s.layouts = s.tabs.iter().map(|&r| (r, tree::layout(r, &kids))).collect();
        s.shown_key = shown;
    }
}

fn inside(r: [f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
}

/// Where everything stands on a screen `rect` with `tabs` tabs.
struct Geo {
    win: [f32; 4],
    /// The inside of the window.
    map: [f32; 4],
    /// Tabs above the window; the rest go down its right side.
    above: usize,
    search: [f32; 4],
    done: [f32; 4],
    fit: [f32; 4],
}

fn geo(rect: [f32; 4], tabs: usize) -> Geo {
    let mut w = (rect[2] - 16.0).max(100.0).floor();
    let mut above = ((w + 4.0) / 32.0) as usize;
    if tabs > above {
        w -= 28.0;
        above = ((w + 4.0) / 32.0) as usize;
    }
    let win = [rect[0] + 8.0, rect[1] + 34.0, w, (rect[3] - 34.0 - 30.0).max(60.0).floor()];
    let map = [win[0] + EDGE, win[1] + HEAD, win[2] - 2.0 * EDGE, win[3] - HEAD - EDGE];
    let y = (rect[1] + rect[3] - 25.0).floor();
    let b = 150.0f32.min(w * 0.31).floor();
    Geo {
        win,
        map,
        above,
        search: [win[0], y, b, 20.0],
        done: [(win[0] + (w - b) / 2.0).floor(), y, b, 20.0],
        fit: [win[0] + w - b, y, b, 20.0],
    }
}

impl Geo {
    /// Tab `n`: its rectangle, its sprite's name and its icon's place in it.
    fn tab(&self, n: usize) -> ([f32; 4], &'static str, [f32; 2]) {
        if n < self.above {
            let x = 32.0 * n as f32;
            let part = if n == 0 {
                "above_left"
            } else if x + 28.0 >= self.win[2] {
                "above_right"
            } else {
                "above_middle"
            };
            ([self.win[0] + x, self.win[1] - 28.0, 28.0, 32.0], part, [6.0, 9.0])
        } else {
            let k = n - self.above;
            let part = if k == 0 { "right_top" } else { "right_middle" };
            ([self.win[0] + self.win[2] - 4.0, self.win[1] + 28.0 * k as f32, 32.0, 28.0], part, [6.0, 5.0])
        }
    }
}

fn current_tab(s: &State) -> Option<usize> {
    let id = s.tab.as_deref();
    s.tabs
        .iter()
        .copied()
        .find(|&r| Some(s.entries[r].id.as_str()) == id)
        .or_else(|| s.tabs.first().copied())
}

/// The view that shows all of tab `root` in map area `m` (at most 100%).
fn fit(l: &Layout, m: [f32; 4]) -> View {
    let b = l.bounds;
    let w = (b[2] - b[0]) * COL + FRAME + 16.0;
    let h = (b[3] - b[1]) * ROW + FRAME + 16.0;
    let zoom = (m[2] / w).min(m[3] / h).clamp(ZOOM_MIN, 1.0);
    View { cx: (b[0] + b[2]) / 2.0 * COL + FRAME / 2.0, cy: (b[1] + b[3]) / 2.0 * ROW + FRAME / 2.0, zoom }
}

fn view_of(s: &mut State, root: usize, m: [f32; 4]) -> View {
    let id = s.entries[root].id.clone();
    if let Some(v) = s.views.get(&id) {
        return *v;
    }
    let v = s.layouts.get(&root).map_or(View { cx: 0.0, cy: 0.0, zoom: 1.0 }, |l| {
        let v = fit(l, m);
        if v.zoom >= 0.45 {
            v
        } else {
            // Too big to read whole: start at the root, as the game does, at half size.
            let zoom = 0.5;
            View { cx: m[2] / 2.0 / zoom - 8.0, cy: l.pos.get(&root).map_or(0.0, |p| p.1 * ROW + FRAME / 2.0), zoom }
        }
    });
    s.views.insert(id, v);
    v
}

/// Screen point of map point `(x, y)` (grid pixels at 100%).
fn to_screen(v: View, m: [f32; 4], x: f32, y: f32) -> [f32; 2] {
    [m[0] + m[2] / 2.0 + (x - v.cx) * v.zoom, m[1] + m[3] / 2.0 + (y - v.cy) * v.zoom]
}

fn matches(s: &State, i: usize) -> bool {
    !s.search.is_empty() && s.plain.get(i).is_some_and(|p| p.contains(&s.search.to_lowercase()))
}

fn frame_sprite(f: Frame, done: bool) -> String {
    let f = match f {
        Frame::Task => "task",
        Frame::Goal => "goal",
        Frame::Challenge => "challenge",
    };
    format!("advancements/{f}_frame_{}", if done { "obtained" } else { "unobtained" })
}

/// The game's window, its borders kept and its sides stretched to `r`.
fn window(draw: &mut dyn DrawContext, r: [f32; 4]) {
    let (l, t, rt, b) = (EDGE, HEAD, EDGE, EDGE);
    let xs = [(0.0, l, r[0], l), (l, 234.0, r[0] + l, r[2] - l - rt), (243.0, rt, r[0] + r[2] - rt, rt)];
    let ys = [(0.0, t, r[1], t), (t, 113.0, r[1] + t, r[3] - t - b), (131.0, b, r[1] + r[3] - b, b)];
    for (i, x) in xs.iter().enumerate() {
        for (j, y) in ys.iter().enumerate() {
            if i != 1 || j != 1 {
                draw.sprite(WINDOW, [x.0, y.0, x.1, y.1], [x.2, y.2, x.3, y.3], None);
            }
        }
    }
}

/// The tab's background, tiled over the map and moving with it.
fn background(draw: &mut dyn DrawContext, name: &str, v: View, m: [f32; 4]) {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    // Zoomed far out, a tile stands for several, so that it stays a pattern and stays cheap.
    let mut size = 16.0 * v.zoom;
    while size < 8.0 {
        size *= 2.0;
    }
    // Whole pixels: between tiles that end inside one, the world would show through as a hairline.
    let size = size.round();
    let o = to_screen(v, m, 0.0, 0.0).map(f32::round);
    let x = o[0] - ((o[0] - m[0]) / size).ceil() * size;
    let y = o[1] - ((o[1] - m[1]) / size).ceil() * size;
    if !draw.tiled_sprite(name, [x, y, m[0] + m[2] - x, m[1] + m[3] - y], size, 0xFFFF_FFFF) {
        draw.fill(m, 0xFF00_0000);
    }
}

fn colored(t: Text, color: &str) -> Text {
    let mut style = TextStyle::default();
    style.color = Some(color.to_owned());
    Text::literal("").append(t).with_style(style)
}

fn width_of(host: &dyn ClientHost, t: &Text) -> f32 {
    host.text_width(t).map_or(0.0, |w| w as f32)
}

/// The hover box's texts for entry `i`, broken as the game breaks them.
fn hover_text(host: &dyn ClientHost, s: &State, i: usize, total: usize) -> HoverText {
    let split = |t: &Text, w: f32| host.text_split(t, w.max(20.0) as i32).unwrap_or_else(|_| vec![t.clone()]);
    let widest = |l: &[Text]| l.iter().map(|t| width_of(host, t)).fold(0.0f32, f32::max);
    let title = split(&s.titles[i].clone().unwrap_or_else(|| Text::literal("")), 163.0);
    let mut width = 29.0 + widest(&title).max(80.0);
    if total > 1 {
        width += width_of(host, &Text::literal(format!("{total}/{total}"))) + 8.0;
    }
    let mut desc: Vec<Text> = Vec::new();
    if let Some(d) = &s.descs[i] {
        let color = if s.entries[i].frame == Frame::Challenge { "dark_purple" } else { "green" };
        let d = colored(d.clone(), color);
        let mut best = f32::MAX;
        for margin in [0.0, 10.0, -10.0, 25.0, -25.0] {
            let lines = split(&d, width - margin);
            let off = (widest(&lines) - width).abs();
            if off < best {
                best = off;
                desc = lines;
            }
            if off <= 10.0 {
                break;
            }
        }
        width = width.max(widest(&desc));
    }
    HoverText { of: i, total, title, desc, width: (width + 8.0).floor() }
}

/// The game's hover box over the advancement whose frame is centred on `c`, always at full size.
fn hover_box(draw: &mut dyn DrawContext, s: &State, h: &HoverText, c: [f32; 2], screen: [f32; 4], m: [f32; 4]) {
    let (x, y) = ((c[0] - 16.0).round(), (c[1] - 13.0).round());
    let w = h.width;
    let bar = 9.0 * h.title.len() as f32 + 17.0;
    let top = y + ((26.0 - bar) / 2.0).trunc();
    let text_h = 9.0 * h.desc.len() as f32;
    let left_side = x + w + 8.0 >= screen[0] + screen[2];
    let up = top + bar + text_h + 6.0 >= m[1] + m[3];
    let left = if left_side { x - w + 32.0 } else { x };
    let (got, done) = s.progress[h.of].as_ref().map_or((0, false), |p| (p.got, p.done));
    let part = if done { 1.0 } else if h.total == 0 { 0.0 } else { got as f32 / h.total as f32 };
    let part_w = (part * w).floor();
    const BOX: [&str; 2] = ["gui/sprites/advancements/box_unobtained", "gui/sprites/advancements/box_obtained"];
    if !h.desc.is_empty() {
        let full = bar + text_h + 6.0;
        let at = if up { top + bar - full } else { top };
        draw.gui_nine_slice("gui/sprites/advancements/title_box", [left, at, w, full], 0xFFFF_FFFF);
    }
    if part >= 1.0 || part_w < 2.0 || part_w > w - 2.0 {
        let full = part >= 1.0 || part_w > w - 2.0;
        draw.gui_nine_slice(BOX[usize::from(full)], [left, top, w, bar], 0xFFFF_FFFF);
    } else {
        for (sprite, from, wide) in [(BOX[1], left, part_w), (BOX[0], left + part_w, w - part_w)] {
            if draw.push_clip([from, top, wide, bar]).is_ok() {
                draw.gui_nine_slice(sprite, [left, top, w, bar], 0xFFFF_FFFF);
                let _ = draw.pop_clip();
            }
        }
    }
    draw.sprite(&frame_sprite(s.entries[h.of].frame, done), [0.0, 0.0, 26.0, 26.0], [x + 3.0, y, 26.0, 26.0], None);
    let mut list = Vec::new();
    let mut put = |t: &Text, x: f32, y: f32| {
        list.push(gui_text!(t.clone(), x as i32, y as i32, 0xFFFF_FFFF, true));
    };
    let title_x = if left_side { left + 5.0 } else { x + 32.0 };
    for (n, l) in h.title.iter().enumerate() {
        put(l, title_x, top + 9.0 + 9.0 * n as f32);
    }
    let desc_y = if up { top - text_h + 1.0 } else { top + bar };
    for (n, l) in h.desc.iter().enumerate() {
        put(l, left + 5.0, desc_y + 9.0 * n as f32);
    }
    let _ = draw.gui_paint(&list);
    if h.total > 1 {
        let count = format!("{got}/{}", h.total);
        let cw = draw.text_width(&count);
        let cx = if left_side { x - cw } else { x + w - cw - 5.0 };
        draw.text(&count, [cx, top + 9.0], 0xFFFF_FFFF, true);
    }
    if let Some(icon) = s.icons[h.of] {
        draw.item(icon, [x + 8.0, y + 5.0], 16.0);
    }
}

fn search_field(draw: &mut dyn DrawContext, s: &State, r: [f32; 4]) {
    let sprite = if s.typing { "gui/sprites/widget/text_field_highlighted" } else { "gui/sprites/widget/text_field" };
    draw.gui_nine_slice(sprite, r, 0xFFFF_FFFF);
    let y = r[1] + 6.0;
    let mut room = r[2] - 10.0;
    if !s.search.is_empty() {
        let n = s.shown_key.iter().enumerate().filter(|(i, v)| **v && matches(s, *i)).count();
        let label = n.to_string();
        let w = draw.text_width(&label);
        draw.text(&label, [r[0] + r[2] - w - 5.0, y], if n == 0 { 0xFFFF_5555 } else { 0xFFAA_AAAA }, true);
        room -= w + 6.0;
    }
    if s.search.is_empty() && !s.typing {
        draw.text(SEARCH, [r[0] + 5.0, y], 0xFF70_7070, true);
        return;
    }
    let blink = crate::started().elapsed().as_millis() / 300 % 2 == 0;
    let mut line = s.search.clone();
    while draw.text_width(&line) + 6.0 > room && !line.is_empty() {
        line.remove(0);
    }
    draw.text(&line, [r[0] + 5.0, y], 0xFFE0_E0E0, true);
    if s.typing && blink {
        let w = draw.text_width(&line);
        draw.text("_", [r[0] + 5.0 + w, y], 0xFFE0_E0E0, true);
    }
}

pub fn draw(host: &dyn ClientHost, draw: &mut dyn DrawContext, rect: [f32; 4], mouse: [f32; 2]) {
    let mut guard = STATE.lock().unwrap_or_else(|p| p.into_inner());
    let s = guard.get_or_insert_with(State::default);
    refresh(host, s);
    let g = geo(rect, s.tabs.len());
    let m = g.map;
    draw.blur_behind();
    draw.draw_menu_background(rect, true);

    let Some(root) = current_tab(s) else {
        draw.fill(m, 0xFF00_0000);
        window(draw, g.win);
        draw.text("Досягнення", [g.win[0] + 8.0, g.win[1] + 6.0], 0xFF40_4040, false);
        let _ = draw.widget_button(g.done, &Text::literal(DONE), true, inside(g.done, mouse));
        return;
    };
    let view = view_of(s, root, m);
    let z = view.zoom;
    let searching = !s.search.is_empty();

    // The map: background, lines, advancements.
    let _ = draw.push_clip(m);
    background(draw, s.entries[root].background.as_deref().unwrap_or("block/stone"), view, m);
    let mut hover: Option<(usize, [f32; 2])> = None;
    if let Some(layout) = s.layouts.get(&root) {
        let centre = |i: usize| -> Option<[f32; 2]> {
            let p = layout.pos.get(&i)?;
            Some(to_screen(view, m, p.0 * COL + FRAME / 2.0, p.1 * ROW + FRAME / 2.0))
        };
        // Lines, as the game draws them: out of the parent, down or up, into the child.
        for (w, color) in [((3.0 * z).max(1.0), 0xFF00_0000), (z.max(0.34), 0xFFFF_FFFF)] {
            for &(p, c) in &layout.links {
                let (Some(a), Some(b)) = (centre(p), centre(c)) else { continue };
                let midx = a[0] + 14.0 * z;
                let h = |x0: f32, x1: f32, y: f32| [x0.min(x1) - w / 2.0, y - w / 2.0, (x1 - x0).abs() + w, w];
                draw.fill(h(a[0], midx, a[1]), color);
                draw.fill([midx - w / 2.0, a[1].min(b[1]) - w / 2.0, w, (b[1] - a[1]).abs() + w], color);
                draw.fill(h(midx, b[0], b[1]), color);
            }
        }
        let size = FRAME * z;
        for (&i, p) in &layout.pos {
            let at = to_screen(view, m, p.0 * COL, p.1 * ROW);
            if at[0] + size < m[0] || at[1] + size < m[1] || at[0] > m[0] + m[2] || at[1] > m[1] + m[3] {
                continue;
            }
            let done = s.progress[i].as_ref().is_some_and(|p| p.done);
            let dim = searching && !matches(s, i);
            let dst = [at[0], at[1], size, size];
            draw.sprite(&frame_sprite(s.entries[i].frame, done), [0.0, 0.0, 26.0, 26.0], dst, dim.then_some(0xFF50_5050));
            if let Some(icon) = s.icons[i] {
                draw.item(icon, [at[0] + 5.0 * z, at[1] + 5.0 * z], 16.0 * z);
            }
            if dim {
                draw.fill([at[0] + 5.0 * z, at[1] + 5.0 * z, 16.0 * z, 16.0 * z], 0xB000_0000);
            }
            if !s.dragging && inside(m, mouse) && inside(dst, mouse) {
                hover = Some((i, [at[0] + size / 2.0, at[1] + size / 2.0]));
            }
        }
    }
    // The game darkens the window under the hover box, not at once.
    let ticks = s.faded_at.map_or(0.0, |t| t.elapsed().as_secs_f32() * 20.0).min(5.0);
    s.faded_at = Some(Instant::now());
    s.fade = if hover.is_some() { (s.fade + 0.06 * ticks).min(0.3) } else { (s.fade - 0.12 * ticks).max(0.0) };
    if s.fade > 0.0 {
        draw.fill(m, ((s.fade * 255.0) as u32) << 24);
    }
    let _ = draw.pop_clip();

    // The window, its title and the tabs.
    window(draw, g.win);
    if let Some(t) = &s.titles[root] {
        let _ = draw.gui_paint(&[gui_text!(
            t.clone(),
            (g.win[0] + 8.0) as i32,
            (g.win[1] + 6.0) as i32,
            0xFF40_4040,
            false
        )]);
    }
    let mut tip: Option<usize> = None;
    for (n, &r) in s.tabs.iter().enumerate() {
        let (at, part, icon_at) = g.tab(n);
        let sel = if r == root { "_selected" } else { "" };
        draw.sprite(&format!("advancements/tab_{part}{sel}"), [0.0, 0.0, at[2], at[3]], at, None);
        let icon_at = [at[0] + icon_at[0], at[1] + icon_at[1]];
        if let Some(icon) = s.icons[r] {
            draw.item(icon, icon_at, 16.0);
        }
        if searching && !s.layouts.get(&r).is_some_and(|l| l.pos.keys().any(|&i| matches(s, i))) {
            draw.fill([icon_at[0], icon_at[1], 16.0, 16.0], 0xA000_0000);
        }
        if inside(at, mouse) {
            tip = Some(r);
        }
    }

    // Under the window: the search, the way out, the whole tree.
    search_field(draw, s, g.search);
    let _ = draw.widget_button(g.done, &Text::literal(DONE), true, inside(g.done, mouse));
    let _ = draw.widget_button(g.fit, &Text::literal(FIT), true, inside(g.fit, mouse));

    if let Some((i, c)) = hover {
        let total = s.progress[i].as_ref().map_or(0, |p| p.total);
        if s.hover.as_ref().is_none_or(|h| h.of != i || h.total != total) {
            s.hover = Some(hover_text(host, s, i, total));
        }
        if let Some(h) = &s.hover {
            hover_box(draw, s, h, c, rect, m);
        }
    } else if let Some(r) = tip {
        let pos = s.layouts.get(&r).map(|l| &l.pos);
        let all = pos.map_or(0, |p| p.len());
        let done = pos.map_or(0, |p| p.keys().filter(|&&i| s.progress[i].as_ref().is_some_and(|p| p.done)).count());
        let title = s.titles[r].clone().unwrap_or_else(|| Text::literal(""));
        let _ = draw.gui_tooltip(&[title, colored(Text::literal(format!("Виконано: {done}/{all}")), "gray")], mouse);
    }
}

/// Changes tab by `step` (round).
fn step_tab(s: &mut State, step: i32) {
    if s.tabs.is_empty() {
        return;
    }
    let at = current_tab(s).and_then(|r| s.tabs.iter().position(|&t| t == r)).unwrap_or(0);
    let to = (at as i32 + step).rem_euclid(s.tabs.len() as i32) as usize;
    s.tab = Some(s.entries[s.tabs[to]].id.clone());
}

fn zoom_at(s: &mut State, m: [f32; 4], at: [f32; 2], factor: f32) {
    let Some(root) = current_tab(s) else { return };
    let mut v = view_of(s, root, m);
    // The map point under `at` stays there.
    let wx = v.cx + (at[0] - m[0] - m[2] / 2.0) / v.zoom;
    let wy = v.cy + (at[1] - m[1] - m[3] / 2.0) / v.zoom;
    let zoom = (v.zoom * factor).clamp(ZOOM_MIN, ZOOM_MAX);
    v.cx = wx - (at[0] - m[0] - m[2] / 2.0) / zoom;
    v.cy = wy - (at[1] - m[1] - m[3] / 2.0) / zoom;
    v.zoom = zoom;
    s.views.insert(s.entries[root].id.clone(), v);
}

fn fit_tab(s: &mut State, m: [f32; 4]) {
    let Some(root) = current_tab(s) else { return };
    if let Some(l) = s.layouts.get(&root) {
        let v = fit(l, m);
        s.views.insert(s.entries[root].id.clone(), v);
    }
}

fn pan(s: &mut State, m: [f32; 4], dx: f32, dy: f32) {
    let Some(root) = current_tab(s) else { return };
    let mut v = view_of(s, root, m);
    v.cx -= dx / v.zoom;
    v.cy -= dy / v.zoom;
    s.views.insert(s.entries[root].id.clone(), v);
}

/// Enter: the next match after the last one, over every tab: that tab, centred on it.
fn next_match(s: &mut State, m: [f32; 4]) {
    if s.search.is_empty() {
        return;
    }
    let mut order: Vec<(usize, usize)> = Vec::new();
    for &r in &s.tabs {
        if let Some(l) = s.layouts.get(&r) {
            let mut v: Vec<usize> = l.pos.keys().copied().filter(|&i| matches(s, i)).collect();
            v.sort_by(|a, b| {
                let (pa, pb) = (l.pos[a], l.pos[b]);
                pa.0.total_cmp(&pb.0).then(pa.1.total_cmp(&pb.1))
            });
            order.extend(v.into_iter().map(|i| (r, i)));
        }
    }
    if order.is_empty() {
        return;
    }
    let k = s.hit_at.and_then(|h| order.iter().position(|&(_, i)| i == h)).map_or(0, |p| (p + 1) % order.len());
    let (r, i) = order[k];
    s.hit_at = Some(i);
    s.tab = Some(s.entries[r].id.clone());
    let p = s.layouts[&r].pos[&i];
    let zoom = view_of(s, r, m).zoom.max(0.75);
    s.views.insert(s.entries[r].id.clone(), View { cx: p.0 * COL + FRAME / 2.0, cy: p.1 * ROW + FRAME / 2.0, zoom });
}

/// A key on our screen; true when it is ours (the game doesn't see it).
pub fn key(rect: [f32; 4], mouse: [f32; 2], key: &str, modifiers: u32) -> bool {
    with(|s| {
        let m = geo(rect, s.tabs.len()).map;
        let ctrl = modifiers & 2 != 0;
        if s.typing {
            match key {
                "key.keyboard.escape" => {
                    s.typing = false;
                    s.search.clear();
                    s.hit_at = None;
                }
                "key.keyboard.backspace" => {
                    if ctrl {
                        s.search.clear();
                    } else {
                        s.search.pop();
                    }
                    s.hit_at = None;
                }
                "key.keyboard.enter" | "key.keyboard.keypad.enter" => next_match(s, m),
                "key.keyboard.tab" => step_tab(s, if modifiers & 1 != 0 { -1 } else { 1 }),
                "key.keyboard.up" => pan(s, m, 0.0, 40.0),
                "key.keyboard.down" => pan(s, m, 0.0, -40.0),
                _ => {}
            }
            // Every other key types (chars come separately) and must not reach the game: E or
            // the inventory key would close the screen.
            return true;
        }
        match key {
            "key.keyboard.f" if ctrl => s.typing = true,
            "key.keyboard.slash" => s.typing = true,
            "key.keyboard.escape" if !s.search.is_empty() => {
                s.search.clear();
                s.hit_at = None;
            }
            "key.keyboard.enter" | "key.keyboard.keypad.enter" => next_match(s, m),
            "key.keyboard.equal" | "key.keyboard.keypad.add" => zoom_at(s, m, [m[0] + m[2] / 2.0, m[1] + m[3] / 2.0], 1.25),
            "key.keyboard.minus" | "key.keyboard.keypad.subtract" => zoom_at(s, m, [m[0] + m[2] / 2.0, m[1] + m[3] / 2.0], 0.8),
            "key.keyboard.0" | "key.keyboard.keypad.0" | "key.keyboard.home" => fit_tab(s, m),
            "key.keyboard.tab" => step_tab(s, if modifiers & 1 != 0 { -1 } else { 1 }),
            "key.keyboard.page.down" => step_tab(s, 1),
            "key.keyboard.page.up" => step_tab(s, -1),
            "key.keyboard.left" => pan(s, m, 40.0, 0.0),
            "key.keyboard.right" => pan(s, m, -40.0, 0.0),
            "key.keyboard.up" => pan(s, m, 0.0, 40.0),
            "key.keyboard.down" => pan(s, m, 0.0, -40.0),
            _ => {
                let _ = mouse;
                return false;
            }
        }
        true
    })
}

pub fn typed(c: char) -> bool {
    with(|s| {
        if !s.typing || c.is_control() {
            return false;
        }
        if s.search.chars().count() < 40 {
            s.search.push(c);
            s.hit_at = None;
        }
        true
    })
}

pub fn wheel(rect: [f32; 4], mouse: [f32; 2], dy: f32) {
    with(|s| {
        let m = geo(rect, s.tabs.len()).map;
        if dy != 0.0 && inside(m, mouse) {
            zoom_at(s, m, mouse, 1.2f32.powf(dy.clamp(-3.0, 3.0)));
        } else if dy != 0.0 && mouse[1] < m[1] {
            // Over the tabs, the wheel goes through them.
            step_tab(s, if dy > 0.0 { -1 } else { 1 });
        }
    })
}

pub fn press(rect: [f32; 4], mouse: [f32; 2], button: i32) {
    with(|s| {
        let g = geo(rect, s.tabs.len());
        s.dragging = false;
        s.typing = inside(g.search, mouse);
        if button != 0 || s.typing {
            return;
        }
        if inside(g.done, mouse) {
            s.close = true;
        } else if inside(g.fit, mouse) {
            fit_tab(s, g.map);
        } else if let Some(n) = (0..s.tabs.len()).find(|&n| inside(g.tab(n).0, mouse)) {
            s.tab = Some(s.entries[s.tabs[n]].id.clone());
        } else if inside(g.map, mouse) {
            s.dragging = true;
        }
    })
}

pub fn drag(rect: [f32; 4], delta: [f32; 2]) {
    with(|s| {
        if s.dragging {
            let m = geo(rect, s.tabs.len()).map;
            pan(s, m, delta[0], delta[1]);
        }
    })
}

pub fn release() {
    with(|s| s.dragging = false);
}
