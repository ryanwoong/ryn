use std::{fs, io, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    Light,
    Dark,
    System,
}

impl Appearance {
    pub fn resolve(self, system: Theme) -> Theme {
        match self {
            Self::Light => Theme::Light,
            Self::Dark => Theme::Dark,
            Self::System => system,
        }
    }

    pub fn load(config: &Path) -> Self {
        match fs::read_to_string(config.join("theme")) {
            Ok(value) if value.trim() == "dark" => Self::Dark,
            Ok(value) if value.trim() == "system" => Self::System,
            _ => Self::Light,
        }
    }

    pub fn save(self, config: &Path) -> io::Result<()> {
        fs::create_dir_all(config)?;
        fs::write(
            config.join("theme"),
            match self {
                Self::Light => "light\n",
                Self::Dark => "dark\n",
                Self::System => "system\n",
            },
        )
    }
}

impl Theme {
    pub fn system() -> Self {
        use gtk::prelude::*;
        let settings = gtk::Settings::default().unwrap();
        if settings.is_gtk_application_prefer_dark_theme()
            || settings
                .gtk_theme_name()
                .is_some_and(|name| name.to_lowercase().contains("dark"))
        {
            Self::Dark
        } else {
            Self::Light
        }
    }

    pub fn watch_system(
        window: &gtk::Window,
        fallback: Theme,
        changed: impl Fn(Self) + Clone + 'static,
    ) {
        use gtk::{gio, glib, prelude::*};
        const BUS: &str = "org.freedesktop.portal.Desktop";
        const OBJECT: &str = "/org/freedesktop/portal/desktop";
        const INTERFACE: &str = "org.freedesktop.portal.Settings";
        const KEY: &str = "org.freedesktop.appearance";
        let update = move |value: glib::Variant| {
            changed(match value.get::<u32>() {
                Some(1) => Self::Dark,
                Some(2) => Self::Light,
                _ => fallback,
            });
        };
        let window = window.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else {
                return;
            };
            let notify = update.clone();
            let Some(window) = window.upgrade() else {
                return;
            };
            let subscription = bus.signal_subscribe(
                Some(BUS),
                Some(INTERFACE),
                Some("SettingChanged"),
                Some(OBJECT),
                Some(KEY),
                gio::DBusSignalFlags::NONE,
                move |_, _, _, _, _, params| {
                    if let Some((_, key, value)) = params.get::<(String, String, glib::Variant)>()
                        && key == "color-scheme"
                    {
                        notify(value);
                    }
                },
            );
            let connection = bus.clone();
            let subscription = std::cell::Cell::new(Some(subscription));
            window.connect_destroy(move |_| {
                if let Some(id) = subscription.take() {
                    connection.signal_unsubscribe(id);
                }
            });
            if let Ok(result) = bus
                .call_future(
                    Some(BUS),
                    OBJECT,
                    INTERFACE,
                    "Read",
                    Some(&(KEY, "color-scheme").to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    3000,
                )
                .await
                && let Some((value,)) = result.get::<(glib::Variant,)>()
            {
                update(value.as_variant().unwrap_or(value));
            }
        });
    }

    pub fn stylesheet(self) -> String {
        let palette = match self {
            Self::Light => include_str!("light.css"),
            Self::Dark => include_str!("dark.css"),
        };
        format!("{palette}\n{}", include_str!("style.css")).replace(
            "100ms",
            &format!(
                "{}ms",
                crate::transitions::duration(crate::transitions::QUICK)
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_run_and_invalid_preferences_use_light_mode() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("ryn");
        assert_eq!(Appearance::load(&config), Appearance::Light);
        Appearance::Dark.save(&config).unwrap();
        assert_eq!(Appearance::load(&config), Appearance::Dark);
        Appearance::Light.save(&config).unwrap();
        assert_eq!(Appearance::load(&config), Appearance::Light);
        fs::write(config.join("theme"), "unknown").unwrap();
        assert_eq!(Appearance::load(&config), Appearance::Light);
    }
}
