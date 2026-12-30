#![cfg_attr(windows, windows_subsystem = "windows")]
#![allow(missing_docs)]

mod app;
mod back;
mod form;
mod gate;
mod jobs;
mod keyring;
mod look;
mod make;
mod others;
mod parts;
mod places;
mod strip;
#[cfg(test)]
mod tests;
mod texts;

use std::process::ExitCode;

use eframe::egui;
use pellicula::sandbox;

fn main() -> ExitCode {
    if let Some(code) = sandbox::helper() {
        return code;
    }
    sandbox::hide_windows();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Pellicula")
            .with_icon(look::icon())
            .with_inner_size([1040.0, 700.0])
            .with_min_inner_size([720.0, 540.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    let open = eframe::run_native(
        "Pellicula",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(&cc.egui_ctx)))),
    );
    if open.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
