// Shortwave - player_gadget.rs
// Copyright (C) 2024-2025  Felix Häcker <haeckerfelix@gnome.org>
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

use std::cell::{Cell, OnceCell};
use std::marker::PhantomData;

use adw::prelude::*;
use adw::subclass::prelude::*;
use formatx::formatx;
use gettextrs::gettext;
use glib::{Properties, subclass};
use gtk::{CompositeTemplate, gio, glib};

use crate::app::SwApplication;
use crate::audio::SwPlayer;
use crate::settings::{Key, settings_manager};
use crate::ui::SwVolumeControl;
use crate::ui::player::scrolling_label::ScrollingLabel;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties, CompositeTemplate)]
    #[template(resource = "/de/haeckerfelix/Shortwave/gtk/player_gadget.ui")]
    #[properties(wrapper_type = super::SwPlayerGadget)]
    pub struct SwPlayerGadget {
        #[template_child]
        gadget_style_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        volume_control: TemplateChild<SwVolumeControl>,
        #[template_child]
        modern_volume_control: TemplateChild<SwVolumeControl>,
        #[template_child]
        modern_speaker: TemplateChild<gtk::Box>,
        #[template_child]
        modern_volume_button: TemplateChild<gtk::VolumeButton>,
        #[template_child]
        modern_window_controls: TemplateChild<gtk::Box>,
        #[template_child]
        modern_content: TemplateChild<gtk::Box>,
        #[template_child]
        gadget_brand_label: TemplateChild<gtk::Label>,

        #[property(get=Self::player)]
        pub player: PhantomData<SwPlayer>,

        /// The window's own size request, put back when the gadget is hidden.
        window_request: Cell<Option<(i32, i32)>>,
        /// Kept alive so its "changed" handler survives; a temporary
        /// settings object is dropped at once and never delivers the signal.
        settings: OnceCell<gio::Settings>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SwPlayerGadget {
        const NAME: &'static str = "SwPlayerGadget";
        type ParentType = adw::Bin;
        type Type = super::SwPlayerGadget;

        fn class_init(klass: &mut Self::Class) {
            Self::bind_template(klass);

            // Types named in the template have to be registered before it is
            // first built, which happens when this type is instantiated.
            ScrollingLabel::static_type();
        }

        fn instance_init(obj: &subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for SwPlayerGadget {
        fn constructed(&self) {
            self.parent_constructed();

            self.gadget_brand_label.set_label(
                &formatx!(
                    gettext("{} INTERNET RADIO"),
                    (*crate::config::NAME).to_uppercase()
                )
                .unwrap(),
            );

            for volume_control in [&*self.volume_control, &*self.modern_volume_control] {
                self.obj()
                    .player()
                    .bind_property("volume", volume_control, "volume")
                    .sync_create()
                    .bidirectional()
                    .build();
            }

            // The modern style uses a GtkVolumeButton, whose level is "value".
            // Unbound, it sat at 0 and always showed the muted icon.
            self.obj()
                .player()
                .bind_property("volume", &*self.modern_volume_button, "value")
                .sync_create()
                .bidirectional()
                .build();

            self.apply_style();
            let settings = settings_manager::settings();
            settings.connect_changed(
                Some(&Key::GadgetPlayerStyle.to_string()),
                glib::clone!(
                    #[weak(rename_to = imp)]
                    self,
                    move |_, _| {
                        imp.apply_style();
                    }
                ),
            );
            self.settings.set(settings).unwrap();
        }
    }

    impl WidgetImpl for SwPlayerGadget {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let (min, nat, min_b, nat_b) = self.parent_measure(orientation, for_size);

            // The gadget window must never be smaller than the row of buttons.
            // Measuring that from the widgets themselves means adding a button
            // raises the floor on its own, instead of a constant going stale.
            let modern = self.gadget_style_stack.visible_child_name().as_deref() == Some("modern");
            if orientation == gtk::Orientation::Horizontal && modern {
                let width = |w: &gtk::Widget| w.measure(gtk::Orientation::Horizontal, -1).0;
                // The display may shrink to nothing, so the content column's
                // minimum is its row of transport buttons, with that row's
                // spacing and margins and the column's negative CSS margin
                // over the speaker face already applied by GTK. Adding a
                // button to the row raises this on its own.
                let floor = width(self.modern_speaker.upcast_ref())
                    + width(self.modern_content.upcast_ref())
                    + width(self.modern_window_controls.upcast_ref());
                let floor = floor.max(0);
                return (min.max(floor), nat.max(floor), min_b, nat_b);
            }
            (min, nat, min_b, nat_b)
        }

        fn map(&self) {
            self.parent_map();
            self.queue_window_minimum();
        }

        fn unmap(&self) {
            self.parent_unmap();
            if let (Some(window), Some((w, h))) = (self.window(), self.window_request.take()) {
                window.set_size_request(w, h);
            }
        }
    }

    impl BinImpl for SwPlayerGadget {}

    impl SwPlayerGadget {
        fn apply_style(&self) {
            let style = settings_manager::string(Key::GadgetPlayerStyle);
            let page = if style == "modern" {
                "modern"
            } else {
                "classic"
            };
            self.gadget_style_stack.set_visible_child_name(page);
            self.queue_window_minimum();
        }

        fn window(&self) -> Option<gtk::Window> {
            self.obj().root().and_downcast::<gtk::Window>()
        }

        /// The main window uses breakpoints, so its minimum size is only its
        /// size request (360×100) and the gadget would be clipped below its own
        /// minimum. While the gadget is shown, raise the window's request to the
        /// gadget's measured minimum, so the window can't be made smaller than
        /// all of its buttons need; the window's own request comes back when
        /// the gadget is hidden. Deferred to idle, because the gadget is mapped
        /// from a breakpoint during a size allocation.
        fn queue_window_minimum(&self) {
            glib::idle_add_local_once(glib::clone!(
                #[weak(rename_to = imp)]
                self,
                move || imp.update_window_minimum()
            ));
        }

        fn update_window_minimum(&self) {
            let obj = self.obj();
            let Some(window) = self.window() else { return };
            if !obj.is_mapped() {
                return;
            }
            let (base_w, base_h) = match self.window_request.get() {
                Some(request) => request,
                None => {
                    let request = window.size_request();
                    self.window_request.set(Some(request));
                    request
                }
            };
            let min_w = obj.measure(gtk::Orientation::Horizontal, -1).0;
            let min_h = obj.measure(gtk::Orientation::Vertical, -1).0;
            window.set_size_request(base_w.max(min_w), base_h.max(min_h));
        }

        fn player(&self) -> SwPlayer {
            SwApplication::default().player()
        }
    }
}

glib::wrapper! {
    pub struct SwPlayerGadget(ObjectSubclass<imp::SwPlayerGadget>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

#[gtk::template_callbacks]
impl SwPlayerGadget {
    pub fn new() -> Self {
        glib::Object::new()
    }
}

impl Default for SwPlayerGadget {
    fn default() -> Self {
        Self::new()
    }
}
