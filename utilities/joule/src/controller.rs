//! Owns the status item and the popover window's lifecycle.
//!
//! The window is created on open and destroyed on close, so while Joule sits
//! idle in the menu bar there is no GPU surface, no layout and no rendering.

use crate::macos::{AnchorRect, ClickOutsideMonitor, StatusItem};
use crate::monitor::Monitor;
use crate::ui::panel::{self, Panel};
use futures::StreamExt;
use futures::channel::mpsc;
use gpui::{
    App, AppContext, Bounds, Context, Entity, Subscription, WindowBackgroundAppearance, WindowBounds,
    WindowHandle, WindowKind, WindowOptions, point, px, size,
};

enum Msg {
    Toggle(AnchorRect),
    Close,
    Quit,
}

pub struct Controller {
    monitor: Entity<Monitor>,
    status: Option<StatusItem>,
    window: Option<WindowHandle<Panel>>,
    click_outside: Option<ClickOutsideMonitor>,
    tx: mpsc::UnboundedSender<Msg>,
    generation: usize,
    _observe: Subscription,
}

impl Controller {
    pub fn install(cx: &mut App) -> Entity<Self> {
        let (tx, mut rx) = mpsc::unbounded::<Msg>();
        let monitor = cx.new(Monitor::new);

        let managed = std::env::args().any(|arg| arg == "--macpack");
        if managed {
            let input = tx.clone();
            std::thread::spawn(move || {
                use std::io::BufRead;
                for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                    if let Some(rect) = line.strip_prefix("panel ") {
                        let values: Vec<f64> = rect.split_whitespace().filter_map(|n| n.parse().ok()).collect();
                        if let [x,y,width,height] = values.as_slice() {
                            let _ = input.unbounded_send(Msg::Toggle(AnchorRect{x:*x,y:*y,width:*width,height:*height}));
                        }
                    }
                }
                let _ = input.unbounded_send(Msg::Quit);
            });
        }
        let controller = cx.new(|cx: &mut Context<Self>| {
            let click_tx = tx.clone();
            let status = (!managed).then(|| StatusItem::new(move |rect| {
                click_tx.unbounded_send(Msg::Toggle(rect)).ok();
            }));
            let observe = cx.observe(&monitor, |this: &mut Self, m, cx| {
                let snap = &m.read(cx).snapshot;
                let title = menu_title(snap.total_watts());
                if let Some(status) = &this.status {status.set_title(&title);} else {println!("watts {title}");}
            });
            Self { monitor, status, window: None, click_outside: None, tx, generation: 0, _observe: observe }
        });

        // AppKit callbacks can't borrow the app, so they post messages that
        // are handled here on GPUI's main-thread executor.
        let handle = controller.downgrade();
        cx.spawn(async move |cx| {
            while let Some(msg) = rx.next().await {
                let alive = handle
                    .update(cx, |c, cx| match msg {
                        Msg::Toggle(rect) => c.toggle(rect, cx),
                        Msg::Quit => cx.quit(),
                        Msg::Close => c.close(cx),
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();

        // `JOULE_OPEN=1` pops the panel at launch (handy for screenshots).
        if std::env::var_os("JOULE_OPEN").is_some() {
            let handle = controller.downgrade();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(600)).await;
                handle
                    .update(cx, |c, cx| {
                        if let Some(rect) = c.status.as_ref().and_then(StatusItem::anchor) {
                            c.open(rect, cx);
                        }
                    })
                    .ok();
                #[cfg(debug_assertions)]
                if let Some(path) = std::env::var_os("JOULE_SNAPSHOT") {
                    // Give the samplers a few ticks and animations time to settle.
                    let delay = std::env::var("JOULE_SNAPSHOT_DELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(4500);
                    cx.background_executor().timer(std::time::Duration::from_millis(delay)).await;
                    handle
                        .update(cx, |c, cx| {
                            if let Some(w) = c.window {
                                w.update(cx, |_, window, _| {
                                    crate::macos::snapshot_window(window, &path.to_string_lossy())
                                })
                                .ok();
                            }
                            cx.quit();
                        })
                        .ok();
                }
            })
            .detach();
        }

        if managed {println!("ready");}
        controller
    }

    fn toggle(&mut self, rect: AnchorRect, cx: &mut Context<Self>) {
        if self.window.is_some() {
            self.close(cx);
        } else {
            self.open(rect, cx);
        }
    }

    fn open(&mut self, anchor: AnchorRect, cx: &mut Context<Self>) {
        let anchor = self.status.as_ref().and_then(StatusItem::anchor).unwrap_or(anchor);
        self.monitor.update(cx, |m, cx| m.set_panel_open(true, cx));
        self.generation += 1;

        // Find the display under the status item and position relative to it.
        let cx_center = anchor.x + anchor.width / 2.0;
        let probe = point(px(cx_center as f32), px((anchor.y + anchor.height / 2.0) as f32));
        let display = cx
            .displays()
            .into_iter()
            .find(|d| d.bounds().contains(&probe))
            .or_else(|| cx.primary_display());
        let Some(display) = display else { return };
        let db = display.bounds();
        let (dx, dy, dw): (f32, f32, f32) = (db.origin.x.into(), db.origin.y.into(), db.size.width.into());

        let width = panel::WIDTH;
        let x = (cx_center as f32 - dx - width / 2.0).clamp(8.0, (dw - width - 8.0).max(8.0));
        let y = (anchor.y + anchor.height) as f32 - dy + 5.0;

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(x), px(y)),
                size: size(px(width), px(panel::last_height())),
            })),
            display_id: Some(display.id()),
            titlebar: None,
            focus: true,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };

        let monitor = self.monitor.clone();
        let me = cx.entity().downgrade();
        let generation = self.generation;
        match cx.open_window(options, |window, cx| {
            cx.new(|cx| Panel::new(monitor, me, generation, window, cx))
        }) {
            Ok(handle) => {
                self.window = Some(handle);
                let tx = self.tx.clone();
                self.click_outside = ClickOutsideMonitor::install(move || {
                    tx.unbounded_send(Msg::Close).ok();
                });
            }
            Err(err) => eprintln!("joule: could not open panel: {err:?}"),
        }
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.click_outside = None;
        if let Some(handle) = self.window.take() {
            // `close` is often called from inside the panel's own event
            // handlers (Esc, footer buttons). GPUI lends a window out while it
            // handles an event, so removing it right here would fail and
            // orphan the panel. Remove it once the current effect cycle ends.
            cx.defer(move |cx| {
                if let Err(err) = handle.update(cx, |_, window, _| window.remove_window()) {
                    eprintln!("joule: could not close panel: {err:?}");
                }
            });
        }
        self.monitor.update(cx, |m, cx| m.set_panel_open(false, cx));
    }
}

fn menu_title(watts: f64) -> String {
    if watts <= 0.0 {
        String::new()
    } else if watts < 10.0 {
        format!("{watts:.1} W")
    } else {
        format!("{watts:.0} W")
    }
}
