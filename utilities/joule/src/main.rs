//! Joule — see which apps and devices are drawing power, from the menu bar.

mod controller;
mod icons;
mod macos;
mod monitor;
mod ui;

use gpui::{Application, Entity, Global};
use joule::sampler;

/// Keeps the controller (and with it the status item) alive for the app's lifetime.
struct Root(#[allow(dead_code)] Entity<controller::Controller>);
impl Global for Root {}

fn main() {
    Application::new().run(|cx| {
        macos::become_accessory_app();
        let root = controller::Controller::install(cx);
        cx.set_global(Root(root));
    });
}
