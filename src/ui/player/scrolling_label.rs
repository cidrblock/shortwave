// Shortwave - scrolling_label.rs
// Copyright (C) 2025  Felix Häcker <haeckerfelix@gnome.org>
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

//! Marquee for labels that are wider than the space available to them.
//!
//! A [`gtk::Label`] on its own can only ellipsize or force its parent to grow.
//! Wrapping it in a [`gtk::ScrolledWindow`] keeps the minimum width small, and
//! this module animates that scroller's horizontal adjustment so the whole text
//! becomes readable. Short text is left alone and never moves.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use glib::ControlFlow;
use gtk::{self, glib};

/// Pause at either end, long enough to read the beginning or the end.
const HOLD: f64 = 1.2;
/// Scroll speed, in pixels per second.
const SPEED: f64 = 40.0;

#[derive(Default)]
struct State {
    /// Current horizontal scroll offset, in pixels.
    offset: f64,
    /// `1.0` while scrolling towards the end, `-1.0` while returning.
    direction: f64,
    /// Seconds left to wait before moving again.
    hold: f64,
    /// Frame time of the previous update; `0` until the first frame.
    last_frame: i64,
}

impl State {
    fn new() -> Self {
        Self {
            direction: 1.0,
            hold: HOLD,
            ..Self::default()
        }
    }

    fn restart(&mut self) {
        self.offset = 0.0;
        self.direction = 1.0;
        self.hold = HOLD;
    }
}

/// Makes `label` scroll inside `scroller` while it is too wide to fit.
///
/// `scroller` must be the direct parent of `label`, with both scrollbar
/// policies set to `never`; otherwise the text becomes draggable instead of
/// being driven by this animation.
pub fn marquee(scroller: &gtk::ScrolledWindow, label: &gtk::Label) {
    let state = Rc::new(RefCell::new(State::new()));

    // New text starts at the beginning again.
    label.connect_notify_local(
        Some("label"),
        glib::clone!(
            #[strong]
            state,
            move |_, _| state.borrow_mut().restart()
        ),
    );

    // A tick callback runs per frame and is dropped together with the widget,
    // so there is no timer to clean up.
    let scroller = scroller.downgrade();
    label.add_tick_callback(move |_label, clock| {
        let Some(scroller) = scroller.upgrade() else {
            return ControlFlow::Break;
        };
        let mut state = state.borrow_mut();
        let adjustment = scroller.hadjustment();
        let overflow = adjustment.upper() - adjustment.page_size();

        // Nothing to scroll: text fits, or there is no allocation yet.
        if overflow < 1.0 || !scroller.is_mapped() {
            if adjustment.value() != 0.0 {
                adjustment.set_value(0.0);
            }
            state.last_frame = 0;
            return ControlFlow::Continue;
        }

        let now = clock.frame_time();
        let elapsed = if state.last_frame == 0 {
            0.0
        } else {
            // Clamp, so a suspended session does not jump the text.
            ((now - state.last_frame) as f64 / 1_000_000.0).min(0.1)
        };
        state.last_frame = now;

        if state.hold > 0.0 {
            state.hold -= elapsed;
        } else {
            state.offset += state.direction * SPEED * elapsed;
            if state.offset >= overflow {
                state.offset = overflow;
                state.direction = -1.0;
                state.hold = HOLD;
            } else if state.offset <= 0.0 {
                state.offset = 0.0;
                state.direction = 1.0;
                state.hold = HOLD;
            }
        }

        // The text may have been resized while scrolling.
        adjustment.set_value(state.offset.min(overflow));
        ControlFlow::Continue
    });
}
