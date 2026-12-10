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

//! A label that scrolls when its text is wider than the space it is given.
//!
//! A [`gtk::Label`] with `wrap = false` and `ellipsize = none` reports the
//! width of its whole text as its *minimum* width, and every container above
//! it has to be at least that wide. That is why a long track title used to
//! push the mini player's buttons out of the window. A [`gtk::ScrolledWindow`]
//! does not help: its minimum width follows its child's.
//!
//! [`ScrollingLabel`] takes over layout for one label child instead, which
//! makes it independent of the text and of the widgets beside it:
//!
//! * it measures itself as zero wide, so it never constrains its parent;
//! * it allocates the label at the label's natural width, so the text is laid
//!   out once and never re-wrapped or ellipsized;
//! * it draws the label shifted by an offset that is animated back and forth
//!   while the text is wider than the widget, clipped to its own bounds.
//!
//! Text that fits is drawn in place and never moves. Because the widget takes
//! its width from its parent, resizing the window or adding and removing
//! widgets beside it changes what scrolls without any further bookkeeping.
//!
//! The tick callback only runs while there is something to scroll, and stops
//! by itself once the text fits again.

use std::cell::RefCell;

use glib::{Properties, subclass};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

/// Seconds the text rests at either end before it turns around.
const HOLD_SECONDS: f64 = 1.2;
/// Distance the text travels per second while it is moving, in pixels.
const SPEED_PIXELS_PER_SECOND: f64 = 40.0;
/// Longest frame interval that is taken into account.
///
/// A minimised window or a suspended session leaves a large gap between two
/// frames; without this cap the text would jump ahead after coming back.
const MAXIMUM_FRAME_SECONDS: f64 = 0.1;

/// Position and direction of the scrolling animation.
struct ScrollState {
    /// Horizontal offset of the label in pixels, `0.0` being the start.
    offset: f64,
    /// `1.0` while moving towards the end, `-1.0` while moving back.
    direction: f64,
    /// Seconds left to rest before moving again.
    hold: f64,
    /// Frame time of the previous tick, `0` until the first tick.
    last_frame: i64,
    /// Handle of the running tick callback, if the text is scrolling.
    tick: Option<gtk::TickCallbackId>,
}

impl Default for ScrollState {
    fn default() -> Self {
        Self {
            offset: 0.0,
            direction: 1.0,
            hold: HOLD_SECONDS,
            last_frame: 0,
            tick: None,
        }
    }
}

impl ScrollState {
    /// Puts the text back at its beginning, at rest.
    fn restart(&mut self) {
        self.offset = 0.0;
        self.direction = 1.0;
        self.hold = HOLD_SECONDS;
        self.last_frame = 0;
    }
}

mod imp {
    use super::*;

    #[derive(Default, Properties)]
    #[properties(wrapper_type = super::ScrollingLabel)]
    pub struct ScrollingLabel {
        pub label: RefCell<Option<gtk::Label>>,
        pub(super) state: RefCell<ScrollState>,

        /// The text to show. A property, rather than only a setter, so a .ui
        /// template can bind it to the player the way the classic page does.
        #[property(get, set = Self::set_text)]
        text: RefCell<String>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ScrollingLabel {
        const NAME: &'static str = "SwScrollingLabel";
        type Type = super::ScrollingLabel;
        type ParentType = gtk::Widget;
        // GtkWidget implements GtkBuildable already; listing it here is what
        // makes the add_child implementation below replace the inherited one.
        type Interfaces = (gtk::Buildable,);
    }

    #[glib::derived_properties]
    impl ObjectImpl for ScrollingLabel {
        fn constructed(&self) {
            self.parent_constructed();

            // The label is drawn wider than this widget on purpose, so it has
            // to be clipped to our allocation rather than painted over whatever
            // sits beside us.
            self.obj().set_overflow(gtk::Overflow::Hidden);

            // Ticking costs a frame clock update every frame, so it is only
            // requested while the widget is on screen.
            self.obj().connect_map(glib::clone!(
                #[weak(rename_to = imp)]
                self,
                move |_| imp.update_scrolling()
            ));
            self.obj().connect_unmap(glib::clone!(
                #[weak(rename_to = imp)]
                self,
                move |_| imp.stop_tick()
            ));
        }

        fn dispose(&self) {
            if let Some(label) = self.label.borrow_mut().take() {
                label.unparent();
            }
        }
    }

    impl WidgetImpl for ScrollingLabel {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let Some(label) = self.label.borrow().clone() else {
                return (0, 0, -1, -1);
            };

            let (child_minimum, child_natural, _, _) = label.measure(orientation, for_size);
            match orientation {
                // The whole point of this widget: it states no width of its own,
                // neither minimum nor natural. Reporting the text width even as
                // a preference would become the natural width of everything
                // above it, and libadwaita then warns that the window is smaller
                // than what it is asked for.
                gtk::Orientation::Horizontal => (0, 0, -1, -1),
                _ => (child_minimum, child_natural, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let Some(label) = self.label.borrow().clone() else {
                return;
            };

            // Allocate the label at its natural width so its text is laid out
            // once; the clip in `snapshot` hides whatever does not fit.
            let natural = label.measure(gtk::Orientation::Horizontal, -1).1;
            label.allocate(natural.max(width), height, baseline, None::<gsk::Transform>);

            // A different allocation means a different amount of the text is
            // visible, so start over and re-evaluate whether to scroll.
            self.state.borrow_mut().restart();
            self.update_scrolling();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let Some(label) = self.label.borrow().clone() else {
                return;
            };

            let obj = self.obj();
            let offset = self.state.borrow().offset as f32;
            let bounds = graphene::Rect::new(0.0, 0.0, obj.width() as f32, obj.height() as f32);

            snapshot.push_clip(&bounds);
            snapshot.translate(&graphene::Point::new(-offset, 0.0));
            obj.snapshot_child(&label, snapshot);
            snapshot.pop();
        }
    }

    impl AccessibleImpl for ScrollingLabel {}

    impl ScrollingLabel {
        fn set_text(&self, text: &str) {
            if let Some(label) = self.label.borrow().as_ref() {
                label.set_label(text);
            }
            self.text.replace(text.to_string());
            self.obj().queue_resize();
        }
    }

    impl BuildableImpl for ScrollingLabel {
        fn add_child(&self, _builder: &gtk::Builder, child: &glib::Object, type_: Option<&str>) {
            if type_.is_some() {
                warn!("ScrollingLabel does not support named children");
                return;
            }
            let Some(label) = child.downcast_ref::<gtk::Label>() else {
                warn!("ScrollingLabel only takes a GtkLabel child");
                return;
            };
            if self.label.borrow().is_some() {
                warn!("ScrollingLabel only takes a single child");
                return;
            }

            // Text given as a property before the child was parsed would
            // otherwise never reach the label.
            if !self.text.borrow().is_empty() {
                label.set_label(&self.text.borrow());
            }

            label.set_parent(&*self.obj());
            *self.label.borrow_mut() = Some(label.clone());

            // New text starts at the beginning again.
            label.connect_notify_local(
                Some("label"),
                glib::clone!(
                    #[weak(rename_to = imp)]
                    self,
                    move |_, _| imp.restart()
                ),
            );
        }
    }

    impl ScrollingLabel {
        /// The label child, if the template provided one.
        pub(super) fn child_label(&self) -> Option<gtk::Label> {
            self.label.borrow().clone()
        }

        /// How much wider the text is than the space available for it.
        fn overflow(&self) -> f64 {
            let Some(label) = self.child_label() else {
                return 0.0;
            };
            let natural = label.measure(gtk::Orientation::Horizontal, -1).1;
            (natural - self.obj().width()) as f64
        }

        /// Starts or stops scrolling to match the current allocation.
        fn update_scrolling(&self) {
            if !self.obj().is_mapped() {
                return;
            }

            if self.overflow() < 1.0 {
                self.stop_tick();
                if self.state.borrow().offset != 0.0 {
                    self.state.borrow_mut().offset = 0.0;
                    self.obj().queue_draw();
                }
            } else {
                self.start_tick();
            }
        }

        fn start_tick(&self) {
            if self.state.borrow().tick.is_some() {
                return;
            }

            let id = self
                .obj()
                .add_tick_callback(|widget, clock| widget.imp().tick(clock));
            self.state.borrow_mut().tick = Some(id);
        }

        fn stop_tick(&self) {
            if let Some(id) = self.state.borrow_mut().tick.take() {
                id.remove();
            }
        }

        fn restart(&self) {
            self.state.borrow_mut().restart();
            self.obj().queue_draw();
            self.update_scrolling();
        }

        /// Moves the text by one frame and reports whether to keep ticking.
        fn tick(&self, clock: &gdk::FrameClock) -> glib::ControlFlow {
            let overflow = self.overflow();
            let mut state = self.state.borrow_mut();

            // The text fits now, for example because the window grew: hand the
            // frame clock back instead of ticking for nothing.
            if overflow < 1.0 {
                state.restart();
                state.tick = None;
                drop(state);
                self.obj().queue_draw();
                return glib::ControlFlow::Break;
            }

            let elapsed = if state.last_frame == 0 {
                0.0
            } else {
                ((clock.frame_time() - state.last_frame) as f64 / 1_000_000.0)
                    .min(MAXIMUM_FRAME_SECONDS)
            };
            state.last_frame = clock.frame_time();

            let previous_offset = state.offset;
            if state.hold > 0.0 {
                state.hold -= elapsed;
            } else {
                state.offset += state.direction * SPEED_PIXELS_PER_SECOND * elapsed;
                if state.offset >= overflow {
                    state.offset = overflow;
                    state.direction = -1.0;
                    state.hold = HOLD_SECONDS;
                } else if state.offset <= 0.0 {
                    state.offset = 0.0;
                    state.direction = 1.0;
                    state.hold = HOLD_SECONDS;
                }
            }

            let moved = state.offset != previous_offset;
            drop(state);

            if moved {
                self.obj().queue_draw();
            }
            glib::ControlFlow::Continue
        }
    }
}

glib::wrapper! {
    /// A single-line label that scrolls when its text does not fit.
    pub struct ScrollingLabel(ObjectSubclass<imp::ScrollingLabel>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ScrollingLabel {
    pub fn new() -> Self {
        glib::Object::new()
    }
}

impl Default for ScrollingLabel {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    //! Exercises the widget without the rest of the application.
    //!
    //! GTK may only be initialised once per process and only used from the
    //! thread that initialised it, so everything happens in one test function
    //! and the harness has to run single-threaded:
    //!
    //! ```text
    //! xvfb-run -a cargo test -- --test-threads=1 scrolling_label
    //! ```

    use super::*;

    /// Longest time to wait for something to happen in one step.
    const TIMEOUT_SECONDS: f64 = 10.0;

    /// Wider than the window it is put in, but not so wide that a grown window
    /// cannot hold it.
    const LONG_TEXT: &str = "Robert Plant - One More Cup of Coffee (Valley Below)";

    /// A scrolling label built the way a .ui template builds it.
    fn scrolling_label(text: &str) -> ScrollingLabel {
        // Types named in a .ui file have to be registered before it is parsed.
        ScrollingLabel::static_type();

        let ui = format!(
            r#"<interface>
                 <object class="SwScrollingLabel" id="scroller">
                   <child>
                     <object class="GtkLabel" id="label">
                       <property name="label">{}</property>
                       <property name="halign">start</property>
                     </object>
                   </child>
                 </object>
               </interface>"#,
            glib::markup_escape_text(text)
        );

        let builder = gtk::Builder::from_string(&ui);
        builder.object::<ScrollingLabel>("scroller").unwrap()
    }

    /// Puts a scrolling label into a window `width` wide and shows it.
    fn label_in_window(text: &str, width: i32) -> (gtk::Window, ScrollingLabel) {
        let window = gtk::Window::builder()
            .default_width(width)
            .decorated(false)
            .build();

        let scroller = scrolling_label(text);
        window.set_child(Some(&scroller));
        window.present();

        (window, scroller)
    }

    /// Runs the main context until `condition` holds or the timeout passes.
    fn wait_until(condition: impl Fn() -> bool) -> bool {
        let context = glib::MainContext::default();
        let deadline =
            std::time::Instant::now() + std::time::Duration::from_secs_f64(TIMEOUT_SECONDS);
        while std::time::Instant::now() < deadline {
            while context.pending() {
                context.iteration(false);
            }
            if condition() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        condition()
    }

    /// Runs the main context for a while without waiting for anything.
    fn run_for(milliseconds: u64) {
        let context = glib::MainContext::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(milliseconds);
        while std::time::Instant::now() < deadline {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn offset(scroller: &ScrollingLabel) -> f64 {
        scroller.imp().state.borrow().offset
    }

    #[test]
    fn scrolls_within_the_width_it_is_given() {
        gtk::init().expect("GTK needs a display; run under xvfb-run");

        // The text must never become a minimum width for the widgets and window
        // above it; that is what the mini player relies on.
        {
            let (_window, scroller) = label_in_window(LONG_TEXT, 200);
            assert!(wait_until(|| scroller.is_mapped()));

            let (minimum, natural, _, _) = scroller.measure(gtk::Orientation::Horizontal, -1);
            assert_eq!(minimum, 0, "text must not add to the minimum width");
            assert_eq!(natural, 0, "text must not add a preferred width either");

            // The text really is wider than the window, or the rest proves
            // nothing about scrolling.
            let label = scroller.imp().child_label().expect("label child");
            let (_, text_width, _, _) = label.measure(gtk::Orientation::Horizontal, -1);
            assert!(text_width > 200, "test text is too narrow: {text_width}");
        }

        // In a window narrower than the text, the widget stays at the width it
        // was given and the text scrolls inside it.
        {
            let (window, scroller) = label_in_window(LONG_TEXT, 200);
            assert!(wait_until(|| scroller.is_mapped()));
            assert!(
                scroller.width() <= 200,
                "text forced the window wider: allocated {}",
                scroller.width()
            );

            // Only the animation produces offsets, so a non-zero offset proves
            // that the text scrolls inside the width it was given.
            assert!(
                wait_until(|| offset(&scroller) > 0.0),
                "text never scrolled"
            );
            window.close();
        }

        // Text that fits is left alone.
        {
            let (window, scroller) = label_in_window("Short", 200);
            assert!(wait_until(|| scroller.is_mapped()));

            // Long enough for the animation to have started if it were going to.
            run_for(1500);
            assert_eq!(offset(&scroller), 0.0, "text that fits must stay still");
            window.close();
        }

        // A window that grows past the text stops the animation and puts the
        // text back at its beginning instead of running off with it.
        {
            let (window, scroller) = label_in_window(LONG_TEXT, 150);
            assert!(wait_until(|| scroller.is_mapped()));
            assert!(
                wait_until(|| offset(&scroller) > 0.0),
                "text never scrolled"
            );

            window.set_size_request(1000, -1);
            assert!(
                wait_until(|| scroller.width() >= 800),
                "window did not grow to fit the text: allocated {}",
                scroller.width()
            );
            assert!(
                wait_until(|| offset(&scroller) == 0.0),
                "text kept scrolling although it fits"
            );
            window.close();
        }
    }
}
