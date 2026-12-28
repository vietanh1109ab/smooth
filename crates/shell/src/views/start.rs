//! Start and search are one panel: typing turns the first into the second.
use crate::state::*;
use crate::ui::*;
use smooth_core::color::Color;
use smooth_core::i18n::{plural, tr};
use smooth_core::{rect, Rect};
use smooth_platform::apps::Folder;

const PAD: f32 = 18.0;
const COLS: usize = 6;
const TILE: f32 = 92.0;
const SHORTCUT: f32 = 86.0;
const HEAD: f32 = 34.0;
pub const ROWS: usize = 7;
const ROW: f32 = 50.0;
/// The card next to the results: its picture, names and button, and a line for everything else that can be done.
const CARD: f32 = 198.0;
const LINE: f32 = 34.0;

/// What is pinned in Start: the user's choice, or else the taskbar's pins.
pub fn pinned(st: &State) -> Vec<String> {
    match &st.cfg.bar.start_pins {
        Some(p) => p.clone(),
        None => st.pins().to_vec(),
    }
}
/// The apps listed below the pins.
fn listed(st: &State) -> &[smooth_platform::apps::App] {
    if st.cfg.search.all_apps {
        &st.apps
    } else {
        &[]
    }
}
fn searching(st: &State) -> bool {
    !st.draft(Field::Search).trim().is_empty()
}

fn list_height(st: &State, preview: bool) -> f32 {
    let pins = pinned(st).len().div_ceil(COLS).max(1);
    let apps = listed(st).len().div_ceil(COLS);
    // Leave part of a row in view to show that there is more below.
    let pins = if preview { pins.min(3) } else { pins };
    let rows = if preview { 2.4 } else { apps as f32 };
    let shortcuts = if st.cfg.search.shortcuts { HEAD + SHORTCUT } else { 0.0 };
    30.0 + pins as f32 * TILE + shortcuts + if apps > 0 { HEAD + rows * TILE } else { 0.0 }
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    if searching(st) {
        let list = (st.results.len().min(ROWS) as f32 * ROW).max(CARD + 3.0 * LINE);
        // Enough for any of them, so that it stays as it is while going through the list.
        let list = st.results.iter().take(ROWS).map(|h| CARD + h.more.len() as f32 * LINE).fold(list, f32::max);
        return (800.0f32.min(ctx.w - 24.0), PAD + 48.0 + 12.0 + list + 12.0 + 20.0 + PAD);
    }
    let list = list_height(st, true);
    (640.0, (PAD + 48.0 + 12.0 + list + 10.0 + 40.0 + PAD).min(ctx.h - 24.0))
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    let top = a.cut_top(48.0);
    ui.field(top, Field::Search, tr("Search apps, files and the web"), Some(g::SEARCH), 15.0);
    a.cut_top(12.0);
    if searching(st) {
        return results(ui, a);
    }
    let mut foot = a.cut_bottom(40.0);
    a.cut_bottom(10.0);
    ui.out.body = Some((a, list_height(st, false)));

    let me = foot.cut_left(260.0);
    let pic = rect(me.x, me.cy() - 15.0, 30.0, 30.0);
    ui.p.fill(pic, 15.0, c.accent);
    let name = if st.user.is_empty() { &st.cfg.general.name } else { &st.user };
    let initial: String = name.chars().next().unwrap_or('S').to_uppercase().collect();
    ui.center(&initial, pic, 13.5, 600, c.on_accent);
    ui.text(name, rect(pic.right() + 10.0, me.y, me.w - 40.0, me.h), 13.0, 600, c.text);
    ui.spot(me.inset(-4.0, 1.0), tr("Account settings"), 16.0, Act::Url("ms-settings:yourinfo".into()));
    for (gl, l, act) in [
        // Behind a menu, so that no single click turns the computer off.
        (g::POWER, tr("Power"), Act::Open(What::Menu(Menu::Power))),
        (g::LOCK, tr("Lock"), Act::Session(Session::Lock)),
        (g::SETTINGS, tr("Windows settings"), Act::Url("ms-settings:".into())),
    ] {
        let b = foot.cut_right(40.0);
        ui.icon_button(b.center(36.0, 36.0), gl, l, act).tip = Some(l.into());
    }
}

fn badge(n: usize) -> String {
    match n {
        0 => String::new(),
        1..=99 => plural(n as u64, "new", "new"),
        _ => "99+".into(),
    }
}

fn folder_icon(ui: &Ui, r: Rect, folder: Folder, color: Color) {
    let p = &ui.p;
    let (x, y) = r.center_point();
    let line = |points: &[(f32, f32)]| p.polyline(points, 1.5, color);
    match folder {
        Folder::Downloads => {
            line(&[(x, y - 7.0), (x, y + 3.0)]);
            line(&[(x - 3.7, y - 0.5), (x, y + 3.2), (x + 3.7, y - 0.5)]);
            line(&[(x - 6.5, y + 5.0), (x - 6.5, y + 6.5), (x - 5.0, y + 7.8), (x + 5.0, y + 7.8), (x + 6.5, y + 6.5), (x + 6.5, y + 5.0)]);
        }
        Folder::Desktop => {
            p.stroke(rect(x - 8.2, y - 7.4, 16.4, 12.0), 2.8, 1.5, color);
            line(&[(x, y + 4.4), (x, y + 7.4)]);
            line(&[(x - 3.4, y + 7.4), (x + 3.4, y + 7.4)]);
        }
        Folder::Documents => {
            let (l, t, r, b) = (x - 5.8, y - 7.8, x + 5.8, y + 7.8);
            line(&[
                (x + 1.2, t),
                (l + 1.8, t),
                (l + 0.5, t + 0.5),
                (l, t + 1.8),
                (l, b - 1.8),
                (l + 0.5, b - 0.5),
                (l + 1.8, b),
                (r - 1.8, b),
                (r - 0.5, b - 0.5),
                (r, b - 1.8),
                (r, t + 4.6),
                (x + 1.2, t),
            ]);
            line(&[(x + 1.2, t), (x + 1.2, t + 4.6), (r, t + 4.6)]);
            line(&[(x - 2.7, y + 0.9), (x + 2.7, y + 0.9)]);
            line(&[(x - 2.7, y + 4.1), (x + 0.9, y + 4.1)]);
        }
        Folder::Pictures => {
            p.stroke(r.center(16.5, 14.7), 3.0, 1.5, color);
            p.arc(x - 2.6, y - 2.2, 1.3, 1.5, 0.0, 1.0, color);
            line(&[(x - 6.8, y + 4.4), (x - 2.6, y + 0.4), (x + 0.6, y + 3.3), (x + 2.8, y + 1.3), (x + 6.8, y + 5.2)]);
        }
        Folder::Videos => {
            p.stroke(r.center(16.5, 14.3), 3.0, 1.5, color);
            line(&[(x - 1.7, y - 2.6), (x + 3.1, y), (x - 1.7, y + 2.6), (x - 1.7, y - 2.6)]);
        }
        Folder::RecycleBin => {
            line(&[(x - 7.0, y - 5.0), (x + 7.0, y - 5.0)]);
            line(&[(x - 2.6, y - 5.0), (x - 2.6, y - 6.6), (x - 1.5, y - 7.7), (x + 1.5, y - 7.7), (x + 2.6, y - 6.6), (x + 2.6, y - 5.0)]);
            line(&[(x - 5.5, y - 5.0), (x - 4.9, y + 6.1), (x - 4.4, y + 7.3), (x - 3.1, y + 7.8), (x + 3.1, y + 7.8), (x + 4.4, y + 7.3), (x + 4.9, y + 6.1), (x + 5.5, y - 5.0)]);
            line(&[(x - 1.7, y - 1.4), (x - 1.7, y + 4.2)]);
            line(&[(x + 1.7, y - 1.4), (x + 1.7, y + 4.2)]);
        }
    }
}

fn shortcut(ui: &mut Ui, r: Rect, folder: Folder, name: &str) {
    let c = ui.c;
    let hot = ui.st.hovered_folder == Some(folder);
    let ink = if c.dark { Color::WHITE } else { Color::BLACK };
    let count = if folder == Folder::Downloads { badge(ui.st.new_downloads) } else { String::new() };
    let spot = ui.spot(r, name, 14.0, Act::Folder(folder));
    spot.glow = None;
    if !count.is_empty() {
        spot.label = format!("{name}, {count}");
    }
    if !ui.p.sees(r) {
        return;
    }
    if hot {
        ui.p.fill_gradient(r, 14.0, &[(0.0, c.accent.alpha(0.13)), (1.0, ink.alpha(0.085))], false);
    } else {
        ui.p.fill(r, 14.0, ink.alpha(0.052));
    }
    ui.p.stroke(r, 14.0, 1.0, if hot { c.accent.alpha(0.36) } else { ink.alpha(0.072) });
    ui.p.clip(rect(r.x, r.y, r.w, 2.0));
    ui.p.stroke(r.inset(1.0, 1.0), 13.0, 1.0, Color::WHITE.alpha(if hot { 0.22 } else { 0.07 }));
    ui.p.unclip();
    let icon = rect(r.cx() - 11.0, r.y + 21.0, 22.0, 22.0);
    folder_icon(ui, icon, folder, if hot { c.accent.mix(ink, 0.26) } else { c.accent });
    ui.center(name, rect(r.x + 4.0, icon.bottom() + 8.0, r.w - 8.0, 15.0), 11.5, 500, if hot { ink } else { c.text.alpha(0.9) });
    if !count.is_empty() {
        let w = (ui.p.measure(&count, 9.5, 600) + 13.0).min(r.w - 10.0);
        let b = rect(r.right() - 5.0 - w, r.y + 5.0, w, 16.0);
        ui.p.fill(b, 8.0, c.accent.alpha(if hot { 0.26 } else { 0.17 }));
        ui.p.stroke(b, 8.0, 1.0, c.accent.alpha(if hot { 0.45 } else { 0.30 }));
        ui.center(&count, b, 9.5, 600, c.accent.mix(ink, if hot { 0.74 } else { 0.5 }));
    }
}

fn tile(ui: &mut Ui, r: Rect, id: &str) {
    let name = ui.st.app_name(id);
    let q = r.inset(4.0, 3.0);
    ui.spot(q, &name, 16.0, Act::Launch(id.into())).alt = Act::Open(What::Menu(Menu::StartApp(id.into())));
    let key = ui.st.cfg.bar.icons.get(id).map_or(id, |s| s.as_str());
    ui.picture(&IconRef::App(key.into()), rect(q.cx() - 20.0, q.y + 12.0, 40.0, 40.0));
    ui.center(&name, rect(q.x + 5.0, q.bottom() - 28.0, q.w - 10.0, 20.0), 12.0, 400, ui.c.text);
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    ui.text(tr("Pinned"), a.cut_top(30.0).inset(6.0, 0.0), 13.0, 600, c.dim);
    let pins = pinned(st);
    if pins.is_empty() {
        ui.text(tr("Right-click an app to pin it here"), a.cut_top(TILE).inset(6.0, 0.0), 13.0, 400, c.faint);
    }
    for row in pins.chunks(COLS) {
        for (id, r) in row.iter().zip(a.cut_top(TILE).columns(COLS, 0.0)) {
            tile(ui, r, id);
        }
    }
    if st.cfg.search.shortcuts {
        ui.text(tr("Shortcuts"), a.cut_top(HEAD).inset(6.0, 0.0), 13.0, 600, c.dim);
        let folders = [
            (Folder::Downloads, tr("Downloads")),
            (Folder::Desktop, tr("Desktop")),
            (Folder::Documents, tr("Documents")),
            (Folder::Pictures, tr("Pictures")),
            (Folder::Videos, tr("Videos")),
            (Folder::RecycleBin, tr("Recycle Bin")),
        ];
        for ((folder, name), r) in folders.into_iter().zip(a.cut_top(SHORTCUT).columns(COLS, 8.0)) {
            shortcut(ui, r, folder, name);
        }
    }
    // The list takes a moment after the start.
    if !listed(st).is_empty() {
        ui.text(tr("All apps"), a.cut_top(HEAD).inset(6.0, 0.0), 13.0, 600, c.dim);
    }
    for row in listed(st).chunks(COLS) {
        for (app, r) in row.iter().zip(a.cut_top(TILE).columns(COLS, 0.0)) {
            tile(ui, r, &app.id);
        }
    }
}

fn results(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let mut foot = a.cut_bottom(20.0);
    for (key, what) in [("Enter", tr("Open")), ("Ctrl + Enter", tr("As administrator")), ("↑ ↓", tr("Choose")), ("Esc", tr("Close"))] {
        let w = ui.p.measure(key, 11.0, 600) + 12.0;
        let k = foot.cut_left(w);
        ui.p.fill(k, 6.0, c.track);
        ui.center(key, k, 11.0, 600, c.dim);
        foot.cut_left(7.0);
        let w = ui.p.measure(what, 11.5, 400) + 18.0;
        ui.text(what, foot.cut_left(w), 11.5, 400, c.faint);
    }
    a.cut_bottom(12.0);
    let mut side = a.cut_right(a.w * 0.4);
    a.cut_right(14.0);
    if st.results.is_empty() {
        ui.empty(a, g::SEARCH, tr("Nothing found"), st.draft(Field::Search));
        return;
    }
    for (i, h) in st.results.iter().take(ROWS).enumerate() {
        let r = a.cut_top(ROW);
        let q = r.inset(0.0, 1.5);
        if i == st.selected {
            ui.out.ring = Some((q, 13.0));
        }
        let s = ui.spot(q, &format!("{}. {}", h.title, h.kind), 13.0, Act::Result(i));
        s.role = Role::Radio(i == st.selected);
        s.alt = match (&h.act, &h.icon) {
            (Act::Launch(id), _) => Act::Open(What::Menu(Menu::StartApp(id.clone()))),
            (_, IconRef::File(p)) => Act::Open(What::Menu(Menu::File(p.clone()))),
            _ => Act::None,
        };
        let mut r = q.inset(10.0, 0.0);
        ui.picture(&h.icon, r.cut_left(30.0).center(28.0, 28.0));
        r.cut_left(12.0);
        let w = ui.p.measure(h.kind, 11.5, 400) + 4.0;
        ui.right(h.kind, r.cut_right(w), 11.5, 400, c.faint);
        r.cut_right(8.0);
        if h.sub.is_empty() {
            ui.text(&h.title, r, 13.5, 600, c.text);
        } else {
            ui.text(&h.title, rect(r.x, r.y + 5.0, r.w, 20.0), 13.5, 600, c.text);
            ui.text(&h.sub, rect(r.x, r.y + 24.0, r.w, 17.0), 11.5, 400, c.dim);
        }
    }
    let Some(h) = st.results.get(st.selected) else { return };
    ui.card(side);
    side = side.inset(14.0, 16.0);
    let file = matches!(h.icon, IconRef::File(_));
    let pic = side.cut_top(if file { 76.0 } else { 62.0 });
    match &h.icon {
        IconRef::File(p) => ui.picture(&IconRef::File(format!("preview:{p}")), pic.center(110.0, 72.0)),
        i => ui.picture(i, pic.center(58.0, 58.0)),
    }
    side.cut_top(10.0);
    ui.center(&h.title, side.cut_top(24.0), 16.0, 600, c.text);
    ui.center(if h.sub.is_empty() { h.kind } else { &h.sub }, side.cut_top(20.0), 12.0, 400, c.dim);
    side.cut_top(12.0);
    ui.button(side.cut_top(36.0), None, tr("Open"), Kind::Primary, Act::Result(st.selected));
    for (gl, l, act) in &h.more {
        if side.h < LINE {
            break;
        }
        side.cut_top(2.0);
        let mut r = side.cut_top(32.0);
        let bad = *gl == g::DELETE;
        ui.spot(r, l, 10.0, act.clone());
        r.cut_left(10.0);
        ui.p.icon(*gl, r.cut_left(18.0), 14.0, if bad { c.bad } else { c.dim });
        r.cut_left(10.0);
        ui.text(l, r, 13.0, 400, if bad { c.bad } else { c.text });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_take_one_row_even_without_a_badge() {
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        let ctx = Ctx { apps: 10, monitor: 1, w: 1920.0, h: 1080.0 };
        assert_eq!(size(&st, ctx), (640.0, 388.0));
        assert_eq!(list_height(&st, false), 242.0);
        st.cfg.search.shortcuts = false;
        assert_eq!(size(&st, ctx), (640.0, 268.0));
        assert_eq!(list_height(&st, false), 122.0);

        st.cfg.bar.start_pins = Some(vec![String::new(); 12]);
        st.apps = vec![Default::default(); 19];
        let off = size(&st, ctx).1;
        assert_eq!(list_height(&st, false), 30.0 + 184.0 + 34.0 + 368.0);
        st.cfg.search.shortcuts = true;
        st.new_downloads = 3;
        assert!((size(&st, ctx).1 - off - 120.0).abs() < 0.001);
        assert_eq!(list_height(&st, false), 30.0 + 184.0 + 120.0 + 34.0 + 368.0);
    }

    #[test]
    fn badge_limits() {
        assert!(badge(0).is_empty());
        assert!(badge(99).contains("99"));
        assert_eq!(badge(100), "99+");
    }
}
