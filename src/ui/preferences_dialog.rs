// Shortwave - preferences_dialog.rs
// Copyright (C) 2021-2025  Felix Häcker <haeckerfelix@gnome.org>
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

use adw::prelude::*;
use adw::subclass::prelude::*;
use formatx::formatx;
use gettextrs::{gettext, ngettext};
use glib::{clone, subclass};
use gtk::{CompositeTemplate, gio, glib};
use url::Url;

use crate::app::SwApplication;
use crate::settings::{Key, settings_manager};

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/de/haeckerfelix/Shortwave/gtk/preferences_dialog.ui")]
    pub struct SwPreferencesDialog {
        // Playback
        #[template_child]
        background_playback_switch: TemplateChild<gtk::Switch>,
        #[template_child]
        notifications_switch: TemplateChild<gtk::Switch>,

        // Appearance
        #[template_child]
        color_scheme_row: TemplateChild<adw::ComboRow>,
        #[template_child]
        gadget_player_style_row: TemplateChild<adw::ComboRow>,

        // Recording
        #[template_child]
        recording_track_directory_row: TemplateChild<adw::ActionRow>,
        #[template_child]
        recording_maximum_duration_row: TemplateChild<adw::SpinRow>,
        #[template_child]
        recording_minimum_duration_row: TemplateChild<adw::SpinRow>,

        // Station List
        #[template_child]
        station_list_url_row: TemplateChild<adw::EntryRow>,
        #[template_child]
        station_list_refresh_button: TemplateChild<gtk::Button>,
        #[template_child]
        station_list_mode_row: TemplateChild<adw::ComboRow>,
        #[template_child]
        station_list_status_row: TemplateChild<adw::ActionRow>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SwPreferencesDialog {
        const NAME: &'static str = "SwSettingsDialog";
        type ParentType = adw::PreferencesDialog;
        type Type = super::SwPreferencesDialog;

        fn class_init(klass: &mut Self::Class) {
            Self::bind_template(klass);
            Self::bind_template_callbacks(klass);
        }

        fn instance_init(obj: &subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for SwPreferencesDialog {
        fn constructed(&self) {
            // Playback
            settings_manager::bind_property(
                Key::BackgroundPlayback,
                &*self.background_playback_switch,
                "active",
            );

            settings_manager::bind_property(
                Key::Notifications,
                &*self.notifications_switch,
                "active",
            );

            // Appearance
            self.color_scheme_row.set_selected(
                match settings_manager::string(Key::ColorScheme).as_str() {
                    "light" => 1,
                    "dark" => 2,
                    _ => 0,
                },
            );
            self.color_scheme_row.connect_selected_notify(|row| {
                let scheme = match row.selected() {
                    1 => "light",
                    2 => "dark",
                    _ => "system",
                };
                settings_manager::set_string(Key::ColorScheme, scheme.to_string());
            });

            self.gadget_player_style_row.set_selected(
                if settings_manager::string(Key::GadgetPlayerStyle) == "modern" {
                    1
                } else {
                    0
                },
            );
            self.gadget_player_style_row.connect_selected_notify(|row| {
                let style = if row.selected() == 1 {
                    "modern"
                } else {
                    "classic"
                };
                settings_manager::set_string(Key::GadgetPlayerStyle, style.to_string());
            });

            // Recording
            let recording_mode_action = settings_manager::create_action(Key::RecordingMode);
            let group = gio::SimpleActionGroup::new();
            group.add_action(&recording_mode_action);
            self.obj().insert_action_group("player", Some(&group));

            settings_manager::bind_property(
                Key::RecordingTrackDirectory,
                &*self.recording_track_directory_row,
                "subtitle",
            );

            self.recording_track_directory_row.connect_activated(clone!(
                #[weak(rename_to = imp)]
                self,
                move |_| {
                    imp.select_recording_save_directory();
                }
            ));

            settings_manager::bind_property(
                Key::RecordingMaximumDuration,
                &*self.recording_maximum_duration_row,
                "value",
            );

            self.recording_maximum_duration_row.connect_input(|row| {
                let mut text = row.text().to_string();
                text.retain(|c| c.is_numeric());

                if let Ok(value) = text.parse::<f64>() {
                    Some(Ok(value * 60.0))
                } else {
                    None
                }
            });

            settings_manager::bind_property(
                Key::RecordingMinimumDuration,
                &*self.recording_minimum_duration_row,
                "value",
            );

            // Station List
            settings_manager::bind_property(
                Key::StationListUrl,
                &*self.station_list_url_row,
                "text",
            );

            self.station_list_refresh_button.connect_clicked(clone!(
                #[weak(rename_to = imp)]
                self,
                move |_| {
                    imp.import_stations();
                }
            ));

            self.station_list_url_row.connect_apply(clone!(
                #[weak(rename_to = imp)]
                self,
                move |_| {
                    imp.import_stations();
                }
            ));
        }
    }

    impl WidgetImpl for SwPreferencesDialog {}

    impl AdwDialogImpl for SwPreferencesDialog {}

    impl PreferencesDialogImpl for SwPreferencesDialog {}

    #[gtk::template_callbacks]
    impl SwPreferencesDialog {
        fn set_station_list_status(&self, message: &str, is_error: bool) {
            if is_error {
                self.station_list_status_row.add_css_class("error");
            } else {
                self.station_list_status_row.remove_css_class("error");
            }

            self.station_list_status_row.set_title(message);
            self.station_list_status_row.set_visible(true);
        }

        fn import_stations(&self) {
            let url = match Url::parse(self.station_list_url_row.text().trim()) {
                Ok(url) if matches!(url.scheme(), "http" | "https") => url,
                _ => {
                    self.set_station_list_status(&gettext("Invalid station list URL"), true);
                    return;
                }
            };

            let replace = self.station_list_mode_row.selected() == 1;

            self.station_list_refresh_button.set_sensitive(false);
            self.set_station_list_status(&gettext("Importing Stations…"), false);

            glib::spawn_future_local(clone!(
                #[weak(rename_to = imp)]
                self,
                async move {
                    let result = SwApplication::default()
                        .library()
                        .update_from_station_list(&url, replace)
                        .await;

                    match result {
                        Ok(count) => {
                            let count = u32::try_from(count).unwrap_or(u32::MAX);
                            let message = formatx!(
                                ngettext("Imported {} station", "Imported {} stations", count),
                                count
                            )
                            .unwrap_or_default();
                            imp.set_station_list_status(&message, false);
                        }
                        Err(err) => {
                            let message = formatx!(gettext("Unable to import stations: {}"), err)
                                .unwrap_or_default();
                            imp.set_station_list_status(&message, true);
                        }
                    }

                    imp.station_list_refresh_button.set_sensitive(true);
                }
            ));
        }

        pub fn select_recording_save_directory(&self) {
            let parent = self
                .obj()
                .root()
                .unwrap()
                .downcast::<gtk::Window>()
                .unwrap();

            let dialog = gtk::FileDialog::new();
            dialog.set_title(&gettext("Select Save Directory"));
            dialog.set_accept_label(Some(&gettext("_Select")));

            dialog.select_folder(
                Some(&parent),
                gio::Cancellable::NONE,
                move |result| match result {
                    Ok(folder) => {
                        debug!("Selected save directory: {:?}", folder.path());
                        settings_manager::set_string(
                            Key::RecordingTrackDirectory,
                            folder.parse_name().to_string(),
                        );
                    }
                    Err(err) => {
                        warn!("Selected directory could not be accessed {err:?}");
                    }
                },
            );
        }

        #[template_callback]
        fn on_maximum_duration_output(row: &adw::SpinRow) -> bool {
            let value = (row.value() / 60.0) as u32;
            let text = formatx!(ngettext("{} min", "{} min", value), value).unwrap();
            row.set_text(&text);
            row.set_width_chars(text.len() as i32);
            true
        }

        #[template_callback]
        fn on_minimum_duration_output(row: &adw::SpinRow) -> bool {
            let value = row.value() as u32;
            let text = formatx!(ngettext("{} sec", "{} sec", value), value).unwrap();
            row.set_text(&text);
            row.set_width_chars(text.len() as i32);
            true
        }
    }
}

glib::wrapper! {
    pub struct SwPreferencesDialog(ObjectSubclass<imp::SwPreferencesDialog>)
        @extends gtk::Widget, adw::Dialog, adw::PreferencesDialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl SwPreferencesDialog {
    pub fn new() -> Self {
        glib::Object::new()
    }
}

impl Default for SwPreferencesDialog {
    fn default() -> Self {
        Self::new()
    }
}
