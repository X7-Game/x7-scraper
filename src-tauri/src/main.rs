// SPDX-License-Identifier: GPL-3.0-or-later
// no console window next to the app on Windows in release builds
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    x7_scraper_lib::run()
}
