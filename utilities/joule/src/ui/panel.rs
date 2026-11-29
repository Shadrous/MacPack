//! The popover shown under the menu bar icon.

use super::theme::{Theme, series};
use crate::controller::Controller;
use crate::icons;
use crate::monitor::{Monitor, Snapshot};
use crate::sampler::{AppUsage, Battery, Device};
use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Entity, FocusHandle, FontWeight, Hsla,
    IntoElement, KeyDownEvent, ParentElement, Render, Rgba, SharedString, Styled,
    WeakEntity, Window, div, ease_out_quint, img, prelude::*, px, relative,
};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const WIDTH: f32 = 360.0;
const MAX_APPS: usize = 7;
/// Below this an app isn't worth a row.
const MIN_WATTS: f64 = 0.005;

pub struct Panel {
    monitor: Entity<Monitor>,
    controller: WeakEntity<Controller>,
    focus: FocusHandle,
    /// Bumped every time the panel opens so entrance animations replay.
    generation: usize,
    /// Natural height of the body (header + details), written during prepaint.
    body_height: Rc<Cell<f32>>,
    /// Natural height of the details, however much of it is scrolled away.
    details_height: Rc<Cell<f32>>,
    /// Window height the layout wants.
    target_height: Option<f32>,
    /// Window height we last asked AppKit for.
    shown_height: f32,
    resize: Option<Resize>,
    /// Details (apps, devices, links) drop-down open?
    expanded: bool,
}

/// An in-flight window height transition.
#[derive(Clone, Copy)]
struct Resize {
    from: f32,
    to: f32,
    start: Instant,
}

const RESIZE_DURATION: Duration = Duration::from_millis(260);

fn resize_duration() -> Duration {
    // Debug: `JOULE_RESIZE_MS` slows the transition down to inspect it.
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("JOULE_RESIZE_MS").ok().and_then(|v| v.parse().ok()) {
        return Duration::from_millis(ms);
    }
    RESIZE_DURATION
}

thread_local! {
    /// Height of the previous panel, so the next one opens at the right size
    /// instead of snapping on its first frame.
    static LAST_HEIGHT: Cell<f32> = const { Cell::new(280.0) };
    /// Whether details were open last time, so the panel reopens the same way.
    static EXPANDED: Cell<bool> = const { Cell::new(false) };
}

pub fn last_height() -> f32 {
    LAST_HEIGHT.with(Cell::get)
}

impl Panel {
    pub fn new(
        monitor: Entity<Monitor>,
        controller: WeakEntity<Controller>,
        generation: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&monitor, |_, _, cx| cx.notify()).detach();
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        window.focus(&focus);
        let shown_height: f32 = window.bounds().size.height.into();
        Self {
            monitor,
            controller,
            focus,
            generation,
            body_height: Rc::new(Cell::new(0.0)),
            details_height: Rc::new(Cell::new(0.0)),
            target_height: None,
            shown_height,
            resize: None,
            expanded: EXPANDED.with(Cell::get) || cfg!(debug_assertions) && std::env::var_os("JOULE_DETAILS").is_some(),
        }
    }

    fn toggle_details(&mut self, cx: &mut Context<Self>) {
        self.expanded = !self.expanded;
        EXPANDED.with(|c| c.set(self.expanded));
        cx.notify();
    }

    fn close(&self, cx: &mut App) {
        if let Some(c) = self.controller.upgrade() {
            c.update(cx, |c, cx| c.close(cx));
        }
    }

    /// Layout measured a new natural height: glide the window there.
    fn retarget(&mut self, height: f32, window: &mut Window, cx: &mut Context<Self>) {
        // Never taller than the screen below the menu bar: the footer (and
        // its chevron and quit button) must stay on screen.
        let height = match crate::macos::available_height(window) {
            Some(max) => height.min(max as f32).floor(),
            None => height,
        };
        if self.target_height.is_some_and(|t| (t - height).abs() < 0.5) {
            return;
        }
        let first = self.target_height.is_none();
        self.target_height = Some(height);
        LAST_HEIGHT.with(|c| c.set(height));
        if first || (self.shown_height - height).abs() < 0.5 {
            // Opening: no animation, just be the right size.
            self.resize = None;
            self.set_window_height(height, window);
        } else {
            // Start from wherever we are, even mid-transition.
            self.resize = Some(Resize { from: self.shown_height, to: height, start: Instant::now() });
        }
        cx.notify();
    }

    fn set_window_height(&mut self, height: f32, window: &mut Window) {
        if (height - self.shown_height).abs() >= 0.25 || self.target_height == Some(height) {
            crate::macos::fit_window_height(window, height as f64);
            self.shown_height = height;
            #[cfg(debug_assertions)]
            if std::env::var_os("JOULE_TRACE_RESIZE").is_some() {
                eprintln!("{:?} height {height:.1}", Instant::now());
            }
        }
    }

    /// Advance the height transition by one frame.
    fn step_resize(&mut self, window: &mut Window) {
        let Some(r) = self.resize else { return };
        let t = (r.start.elapsed().as_secs_f32() / resize_duration().as_secs_f32()).min(1.0);
        let eased = 1.0 - (1.0 - t).powi(3); // ease-out cubic
        let h = r.from + (r.to - r.from) * eased;
        if t >= 1.0 {
            self.resize = None;
            self.set_window_height(r.to, window);
        } else {
            self.set_window_height(h, window);
            window.request_animation_frame();
        }
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.step_resize(window);

        let t = Theme::for_appearance(window.appearance());
        let snap = self.monitor.read(cx).snapshot.clone();
        let gen_ = self.generation;

        // Keep icon cache bounded to what's on screen.
        icons::retain_apps(|k| snap.apps.iter().take(MAX_APPS + 4).any(|a| a.key == k));

        // The body keeps its natural height; its parent clips it. While the
        // window glides to a new size the body is either revealed or tucked
        // away under the pinned footer, so nothing ever jumps or gaps. When
        // the screen is too short for everything, the window stops at the
        // bottom of the screen and the details scroll between the pinned
        // header and footer.
        let details = div()
            .flex()
            .flex_col()
            .flex_none()
            .when(self.expanded, |d| {
                d.child(divider(&t))
                    .child(apps_section(&snap, &t, gen_))
                    .when(!snap.devices.is_empty(), |d| {
                        d.child(divider(&t)).child(devices_section(&snap.devices, &t))
                    })
                    .child(links(&t, self.controller.clone()))
            });

        let details_height = self.details_height.clone();
        let scroller = div()
            .on_children_prepainted(move |bounds, _, _| {
                details_height.set(bounds.first().map_or(0.0, |b| b.size.height.into()));
            })
            .id("details-scroll")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .child(details);

        // Children prepaint first, so the details height is known by the
        // time this runs: natural body height = header + all the details.
        let body_height = self.body_height.clone();
        let details_height = self.details_height.clone();
        let body = div()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_children_prepainted(move |bounds, _, _| {
                if let Some(h) = bounds.first() {
                    let header: f32 = h.size.height.into();
                    body_height.set(header + details_height.get());
                }
            })
            .child(div().flex_none().child(header(&snap, &t, gen_)))
            .child(scroller);

        let expanded = self.expanded;
        let footer_bar = div()
            .flex_none()
            .child(divider(&t))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(46.))
                    .child(
                        div()
                            .id("details")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(44.))
                            .h(px(24.))
                            .rounded_full()
                            .hover(|s| s.bg(t.surface_hover))
                            .cursor_pointer()
                            .child(symbol(if expanded { "chevron.up" } else { "chevron.down" }, t.glyph_muted, 12.))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_details(cx))),
                    )
                    .child(div().absolute().right(px(12.)).child(quit_button(&t))),
            );

        // The panel's children prepaint after the body's, so by now the body
        // height for this frame is known. Add the footer and the 1px borders.
        let entity = cx.entity().downgrade();
        let handle = window.window_handle();
        let body_height = self.body_height.clone();
        let panel = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.panel)
            .border_1()
            .border_color(t.panel_border)
            .rounded(px(14.))
            .overflow_hidden()
            .font_family(".SystemUIFont")
            .text_color(t.text)
            .on_children_prepainted(move |bounds, _, cx| {
                let Some(footer) = bounds.get(1) else { return };
                let footer_h: f32 = footer.size.height.into();
                let wanted = (body_height.get() + footer_h + 2.0).ceil();
                let entity = entity.clone();
                // Can't touch the entity mid-frame; schedule it right after.
                cx.defer(move |cx| {
                    if let Some(e) = entity.upgrade() {
                        handle
                            .update(cx, |_, window, cx| e.update(cx, |p, cx| p.retarget(wanted, window, cx)))
                            .ok();
                    }
                });
            })
            .child(body)
            .child(footer_bar);

        div()
            .id("root")
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    this.close(cx);
                }
            }))
            .child(panel)
    }
}

// ───────────────────────────── header ─────────────────────────────

fn header(snap: &Snapshot, t: &Theme, gen_: usize) -> impl IntoElement {
    let b = &snap.battery;
    let total = snap.total_watts();

    let headline = if b.present {
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(34.))
                    .font_weight(FontWeight::BOLD)
                    .line_height(px(38.))
                    .child(format!("{}%", b.percent)),
            )
            .child(battery_glyph(b, t))
            .into_any_element()
    } else {
        div()
            .text_size(px(22.))
            .font_weight(FontWeight::BOLD)
            .child("Desktop Mac")
            .into_any_element()
    };

    let draw = div()
        .flex()
        .flex_col()
        .items_end()
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(3.))
                .child(
                    div()
                        .text_size(px(26.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(px(30.))
                        .child(number(total)),
                )
                .child(div().text_size(px(13.)).text_color(t.text_muted).child(unit(total))),
        )
        .child(label("SYSTEM DRAW", t));

    div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .px(px(16.))
        .pt(px(14.))
        .pb(px(14.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(symbol("bolt.fill", t.glyph, 12.))
                .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child("Joule")),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .items_end()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(headline)
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(t.text_muted)
                                .child(status_line(b)),
                        ),
                )
                .child(draw),
        )
        .child(share_bar(snap, t, gen_))
        .child(stat_row(b, t))
}

fn status_line(b: &Battery) -> String {
    let eta = b.minutes_remaining.map(|m| format!("{}h {:02}m", m / 60, m % 60));
    if !b.present {
        return "Powered by AC".into();
    }
    match (b.plugged_in, b.charging, b.fully_charged) {
        (true, _, true) => "Fully charged · on power adapter".into(),
        (_, true, _) => match eta {
            Some(e) => format!("Charging · {e} until full"),
            None => "Charging".into(),
        },
        (true, false, _) => "On power adapter · not charging".into(),
        _ => match eta {
            Some(e) => format!("On battery · {e} left"),
            None => "On battery · estimating…".into(),
        },
    }
}

fn battery_glyph(b: &Battery, t: &Theme) -> impl IntoElement {
    let fill = t.level(b.percent, b.charging);
    let frac = (b.percent as f32 / 100.0).clamp(0.04, 1.0);
    div()
        .flex()
        .items_center()
        .gap(px(1.5))
        .child(
            div()
                .relative()
                .w(px(30.))
                .h(px(15.))
                .p(px(2.))
                .rounded(px(4.5))
                .border_1()
                .border_color(t.text_faint)
                .child(div().h_full().w(relative(frac)).rounded(px(2.5)).bg(fill))
                .when(b.charging, |d| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(symbol("bolt.fill", if t.dark { 0xFFFFFF } else { 0x1D1D1F }, 10.)),
                    )
                }),
        )
        .child(div().w(px(2.)).h(px(5.)).rounded_r(px(1.)).bg(t.text_faint))
}

/// Stacked bar: each app's share of the total draw, in its series colour.
fn share_bar(snap: &Snapshot, t: &Theme, gen_: usize) -> impl IntoElement {
    let total = snap.total_watts().max(0.001);
    let mut segments: Vec<(f32, Rgba)> = visible_apps(&snap.apps)
        .iter()
        .enumerate()
        .map(|(i, a)| ((a.watts / total) as f32, series(i)))
        .filter(|(f, _)| *f > 0.004)
        .collect();
    let used: f32 = segments.iter().map(|s| s.0).sum();
    if used < 1.0 {
        segments.push(((1.0 - used).max(0.0), t.other));
    }
    let norm: f32 = segments.iter().map(|s| s.0).sum::<f32>().max(0.001);

    div()
        .flex()
        .w_full()
        .h(px(8.))
        .gap(px(2.))
        .children(segments.into_iter().enumerate().map(move |(i, (f, c))| {
            div().h_full().rounded(px(3.)).bg(c).w(relative(f / norm)).flex_shrink()
                .with_animation(
                    ("seg", gen_ * 64 + i),
                    Animation::new(Duration::from_millis(650 + i as u64 * 60)).with_easing(ease_out_quint()),
                    move |d, delta| d.opacity(delta).w(relative(f / norm * delta)),
                )
        }))
}

fn stat_row(b: &Battery, t: &Theme) -> impl IntoElement {
    let flow = if b.adapter_watts > 0.1 {
        ("Adapter", format_watts(b.adapter_watts))
    } else if b.battery_watts > 0.05 {
        ("Discharge", format_watts(b.battery_watts))
    } else if b.battery_watts < -0.05 {
        ("Charge", format_watts(-b.battery_watts))
    } else {
        ("Battery", "idle".into())
    };
    let stats: Vec<(&str, String)> = vec![
        flow,
        ("Health", b.health_percent.map(|h| format!("{h}%")).unwrap_or("—".into())),
        ("Cycles", b.cycle_count.map(|c| c.to_string()).unwrap_or("—".into())),
        ("Temp", b.temperature_c.map(|c| format!("{c:.0}°C")).unwrap_or("—".into())),
    ];
    div().flex().gap(px(6.)).children(stats.into_iter().map(|(k, v)| {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .gap(px(1.))
            .px(px(8.))
            .py(px(6.))
            .rounded(px(8.))
            .bg(t.surface)
            .child(div().text_size(px(9.5)).font_weight(FontWeight::MEDIUM).text_color(t.text_faint).child(k.to_uppercase()))
            .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(v))
    }))
}

// ───────────────────────────── apps ─────────────────────────────

fn visible_apps(apps: &[AppUsage]) -> Vec<&AppUsage> {
    apps.iter().filter(|a| a.watts >= MIN_WATTS).take(MAX_APPS).collect()
}

fn apps_section(snap: &Snapshot, t: &Theme, gen_: usize) -> impl IntoElement {
    let shown = visible_apps(&snap.apps);
    let max = shown
        .first()
        .map(|a| a.watts)
        .unwrap_or(0.0)
        .max(0.001);
    let rest: Vec<&AppUsage> = snap.apps.iter().filter(|a| a.watts >= MIN_WATTS).skip(MAX_APPS).collect();

    let mut list = div().flex().flex_col().gap(px(1.));
    if snap.samples < 2 {
        list = list.child(empty("Measuring…", t));
    } else if shown.is_empty() {
        list = list.child(empty("Nothing is drawing noticeable power. Nice.", t));
    }
    for (i, app) in shown.iter().enumerate() {
        let icon = match &app.bundle {
            Some(path) => icons::app(path).map(|i| img(i).size(px(26.)).into_any_element()),
            None => None,
        }
        .unwrap_or_else(|| glyph_tile("terminal.fill", t));
        let mut subtitle = plural(app.processes, "process", "processes");
        if app.cpu >= 0.5 {
            subtitle.push_str(&format!(" · {:.0}% CPU", app.cpu));
        }
        if app.gpu_watts >= 0.05 {
            subtitle.push_str(&format!(" · {} GPU", format_watts(app.gpu_watts)));
        }
        list = list.child(usage_row(("app", i), icon, app.name.clone().into(), subtitle, app.watts, Some(max), series(i), t, gen_, i));
    }
    if !rest.is_empty() {
        let w: f64 = rest.iter().map(|a| a.watts).sum();
        list = list.child(usage_row(
            ("app", 98),
            glyph_tile("ellipsis", t),
            format!("{} more", plural(rest.len() as u32, "app", "apps")).into(),
            rest.iter().take(3).map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "),
            w,
            Some(max),
            t.other,
            t,
            gen_,
            MAX_APPS,
        ));
    }
    // What no single app owns, measured where possible.
    if snap.samples >= 2 {
        let b = &snap.breakdown;
        let rows: [(&'static str, &'static str, f64); 4] = [
            ("System processes", "gearshape.2", b.system_cpu),
            ("Graphics", "cpu", b.gpu_other),
            ("Neural Engine", "brain", b.neural_engine),
            ("Display & other", "display", b.display_other),
        ];
        for (k, (name, glyph, watts)) in rows.into_iter().enumerate() {
            if watts >= 0.05 {
                list = list.child(usage_row(
                    ("hw", k),
                    glyph_tile(glyph, t),
                    name.into(),
                    String::new(),
                    watts,
                    None,
                    t.other,
                    t,
                    gen_,
                    MAX_APPS + 1 + k,
                ));
            }
        }
    }

    section("ENERGY BY APP", Some("POWER"), t).child(list)
}

#[allow(clippy::too_many_arguments)]
fn usage_row(
    id: (&'static str, usize),
    icon: AnyElement,
    name: SharedString,
    subtitle: String,
    watts: f64,
    // Scale for the bar (the top app's draw); `None` draws no bar.
    max: Option<f64>,
    color: Rgba,
    t: &Theme,
    gen_: usize,
    ix: usize,
) -> impl IntoElement {
    let frac = max.map(|m| (watts / m).clamp(0.02, 1.0) as f32);
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(8.))
        .py(px(5.))
        .rounded(px(8.))
        .hover(|s| s.bg(t.surface_hover))
        .child(div().flex_none().size(px(26.)).flex().items_center().justify_center().child(icon))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.))
                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).truncate().child(name))
                .when(!subtitle.is_empty(), |d| {
                    d.child(div().text_size(px(11.)).text_color(t.text_muted).truncate().child(subtitle))
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .items_end()
                .gap(px(4.))
                .w(px(64.))
                .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(format_watts(watts)))
                .when_some(frac, |d, frac| {
                    d.child(div().w_full().h(px(4.)).rounded_full().bg(t.track).flex().child(
                        div().h_full().rounded_full().bg(color).w(relative(frac)).with_animation(
                            ("bar", gen_ * 64 + ix),
                            Animation::new(Duration::from_millis(500 + ix as u64 * 45)).with_easing(ease_out_quint()),
                            move |d, delta| d.w(relative(frac * delta)),
                        ),
                    ))
                }),
        )
}

// ───────────────────────────── devices ─────────────────────────────

fn devices_section(devices: &[Device], t: &Theme) -> impl IntoElement {
    let mut list = div().flex().flex_col().gap(px(1.));
    for (i, d) in devices.iter().enumerate() {
        list = list.child(
            div()
                .id(("dev", i))
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(8.))
                .py(px(5.))
                .rounded(px(8.))
                .hover(|s| s.bg(t.surface_hover))
                .child(glyph_tile(d.kind.symbol(), t))
                .child(div().flex_1().min_w(px(0.)).text_size(px(13.)).font_weight(FontWeight::MEDIUM).truncate().child(d.name.clone()))
                .child(
                    div()
                        .flex()
                        .gap(px(5.))
                        .children(d.levels.iter().map(|l| level_pill(l.label, l.percent, t).into_any_element()))
                        .when_some(d.watts, |row, w| row.child(watts_pill(w, t))),
                ),
        );
    }
    section("DEVICES", None, t).child(list)
}

/// Power the Mac is feeding the device, e.g. a charging phone.
fn watts_pill(watts: f64, t: &Theme) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(8.))
        .py(px(3.))
        .rounded_full()
        .bg(t.surface)
        .child(symbol("bolt.fill", t.glyph_muted, 10.))
        .child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).child(format_watts(watts)))
}

fn level_pill(label: Option<&'static str>, percent: u8, t: &Theme) -> impl IntoElement {
    let c = t.level(percent, false);
    div()
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(7.))
        .py(px(3.))
        .rounded_full()
        .bg(t.surface)
        .when_some(label, |d, l| d.child(div().text_size(px(10.)).text_color(t.text_faint).font_weight(FontWeight::SEMIBOLD).child(l)))
        .child(
            div().w(px(16.)).h(px(6.)).rounded_full().bg(t.track).child(
                div().h_full().rounded_full().bg(c).w(relative((percent as f32 / 100.0).max(0.08))),
            ),
        )
        .child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).child(format!("{percent}%")))
}

// ───────────────────────────── footer ─────────────────────────────

/// Shortcuts shown at the bottom of the details drop-down.
fn links(t: &Theme, controller: WeakEntity<Controller>) -> impl IntoElement {
    let pill = |id: &'static str, icon: &'static str, text: &'static str| {
        div()
            .id(id)
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(7.))
            .h(px(30.))
            .rounded_full()
            .bg(t.surface)
            .hover(|s| s.bg(t.surface_hover))
            .cursor_pointer()
            .child(symbol(icon, t.glyph, 13.))
            .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(text))
    };
    let c1 = controller.clone();
    let c2 = controller;
    div()
        .flex()
        .gap(px(6.))
        .px(px(14.))
        .pt(px(2.))
        .pb(px(12.))
        .child(pill("monitor", "chart.bar.xaxis", "Activity Monitor").on_click(move |_, _, cx| {
            cx.open_url("file:///System/Applications/Utilities/Activity%20Monitor.app");
            close(&c1, cx);
        }))
        .child(pill("settings", "gearshape", "Battery Settings").on_click(move |_, _, cx| {
            cx.open_url("x-apple.systempreferences:com.apple.Battery-Settings.extension");
            close(&c2, cx);
        }))
}

fn quit_button(t: &Theme) -> impl IntoElement {
    div()
        .id("quit")
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(t.surface)
        .hover(|s| s.bg(t.red.into_hsla_alpha(0.22)))
        .cursor_pointer()
        .child(symbol("power", t.glyph, 12.))
        .on_click(|_, _, cx| cx.quit())
}

fn close(c: &WeakEntity<Controller>, cx: &mut App) {
    if let Some(c) = c.upgrade() {
        c.update(cx, |c, cx| c.close(cx));
    }
}

// ───────────────────────────── bits ─────────────────────────────

fn section(title: &'static str, trailing: Option<&'static str>, t: &Theme) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .px(px(8.))
        .py(px(10.))
        .child(
            div()
                .flex()
                .justify_between()
                .px(px(8.))
                .child(label(title, t))
                .when_some(trailing, |d, s| d.child(label(s, t))),
        )
}

fn label(text: &'static str, t: &Theme) -> impl IntoElement {
    div().text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.text_faint).child(text)
}

fn divider(t: &Theme) -> impl IntoElement {
    div().mx(px(16.)).h(px(1.)).bg(t.divider)
}

fn empty(text: &'static str, t: &Theme) -> impl IntoElement {
    div().px(px(8.)).py(px(8.)).text_size(px(12.)).text_color(t.text_muted).child(text)
}

fn symbol(name: &'static str, rgb: u32, size: f32) -> AnyElement {
    match icons::symbol(name, rgb) {
        Some(i) => img(i).size(px(size)).into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

fn glyph_tile(name: &'static str, t: &Theme) -> AnyElement {
    div()
        .size(px(26.))
        .rounded(px(7.))
        .bg(t.surface_hover)
        .flex()
        .items_center()
        .justify_center()
        .child(symbol(name, t.glyph_muted, 14.))
        .into_any_element()
}

fn plural(n: u32, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn number(w: f64) -> String {
    if w < 1.0 { format!("{:.0}", w * 1000.0) } else if w < 10.0 { format!("{w:.1}") } else { format!("{w:.0}") }
}

fn unit(w: f64) -> &'static str {
    if w < 1.0 { "mW" } else { "W" }
}

pub fn format_watts(w: f64) -> String {
    if w < 1.0 { format!("{:.0} mW", w * 1000.0) } else if w < 10.0 { format!("{w:.2} W") } else { format!("{w:.1} W") }
}

trait Alpha {
    fn into_hsla_alpha(self, a: f32) -> Hsla;
}
impl Alpha for Rgba {
    fn into_hsla_alpha(self, a: f32) -> Hsla {
        let mut h: Hsla = self.into();
        h.a = a;
        h
    }
}
