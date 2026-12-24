//! Pictures of people on the Git page: their GitHub avatar in a circle, or
//! their initials on a colour from their name until it loads or when they
//! have none. Avatars are kept for a week in ryn's cache folder.
use crate::git::github;
use gtk::{
    cairo,
    gdk_pixbuf::{InterpType, Pixbuf, PixbufLoader},
    gio,
    glib::{self, WeakRef},
    prelude::*,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    time::{Duration, SystemTime},
};

/// How long a saved avatar is used before it's fetched again.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
/// Initials colours, from the theme.
const COLORS: [&str; 5] = [
    "ryn_link",
    "ryn_live",
    "ryn_claude",
    "ryn_warning",
    "ryn_danger",
];

thread_local! {
    /// Avatars by login. None when GitHub had no picture or couldn't be reached.
    static PICTURES: RefCell<HashMap<String, Option<Pixbuf>>> = Default::default();
    /// Widgets to draw again once a login's avatar arrives.
    static WAITING: RefCell<HashMap<String, Vec<WeakRef<gtk::Widget>>>> = Default::default();
}

/// Someone shown with a picture.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    /// Their GitHub login, which finds their avatar.
    pub login: Option<String>,
}

impl Person {
    /// A commit's author, matched to GitHub by a no-reply address or by `authors`.
    pub fn author(name: &str, email: &str, authors: &HashMap<String, String>) -> Self {
        let login =
            github::noreply_login(email).or_else(|| authors.get(&email.to_lowercase()).cloned());
        Self {
            name: name.to_owned(),
            login,
        }
    }

    pub fn login(login: &str) -> Self {
        Self {
            name: login.to_owned(),
            login: Some(login.to_owned()).filter(|l| !l.is_empty()),
        }
    }
}

/// Up to two initials, such as "RW" for "Ryan Wong".
pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| c.is_whitespace() || c == '.' || c == '_' || c == '-')
        .filter(|w| !w.is_empty())
        .collect();
    let pick = |word: &str| word.chars().next().map(|c| c.to_uppercase().to_string());
    match words.as_slice() {
        [] => "?".into(),
        [one] => pick(one).unwrap_or_default(),
        [first, .., last] => pick(first).unwrap_or_default() + &pick(last).unwrap_or_default(),
    }
}

/// A GitHub login, which is letters, digits and single hyphens.
fn valid(login: &str) -> bool {
    !login.is_empty()
        && login.len() <= 39
        && login.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn folder() -> PathBuf {
    glib::user_cache_dir().join("ryn").join("avatars")
}

/// The avatar's bytes, from the cache or from GitHub. Runs in the background.
fn fetch(login: &str) -> Option<Vec<u8>> {
    let file = folder().join(format!("{login}.img"));
    let fresh = std::fs::metadata(&file)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < KEEP);
    if fresh && let Ok(bytes) = std::fs::read(&file) {
        return Some(bytes);
    }
    let url = format!("https://avatars.githubusercontent.com/{login}?s=96");
    let bytes = crate::runtime::run(async move {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| e.to_string())?;
        let response = client
            .get(url)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| e.to_string())?;
        response
            .bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| e.to_string())
    })
    .ok()?;
    if std::fs::create_dir_all(folder()).is_ok() {
        let _ = std::fs::write(&file, &bytes);
    }
    Some(bytes)
}

fn decode(bytes: &[u8]) -> Option<Pixbuf> {
    let loader = PixbufLoader::new();
    loader.write(bytes).ok()?;
    loader.close().ok()?;
    loader.pixbuf()
}

/// The avatar for `login` once it has loaded. Asks for it the first time, and
/// draws `widget` again when it arrives.
fn picture(login: &str, widget: &gtk::Widget) -> Option<Pixbuf> {
    if !valid(login) {
        return None;
    }
    if let Some(found) = PICTURES.with_borrow(|p| p.get(login).cloned()) {
        return found;
    }
    let first = WAITING.with_borrow_mut(|waiting| {
        let list = waiting.entry(login.to_owned()).or_default();
        list.push(widget.downgrade());
        list.len() == 1
    });
    if first {
        let login = login.to_owned();
        glib::MainContext::default().spawn_local(async move {
            let name = login.clone();
            let bytes = gio::spawn_blocking(move || fetch(&name))
                .await
                .ok()
                .flatten();
            let pixbuf = bytes.as_deref().and_then(decode);
            PICTURES.with_borrow_mut(|p| p.insert(login.clone(), pixbuf));
            let widgets = WAITING
                .with_borrow_mut(|w| w.remove(&login))
                .unwrap_or_default();
            for widget in widgets.iter().filter_map(WeakRef::upgrade) {
                widget.queue_draw();
            }
        });
    }
    None
}

fn hash(text: &str) -> usize {
    text.bytes()
        .fold(5381usize, |h, b| h.wrapping_mul(33) ^ usize::from(b))
}

/// Draws `person` in a circle of `radius` around (`x`, `y`).
pub fn draw(
    widget: &impl IsA<gtk::Widget>,
    cr: &cairo::Context,
    x: f64,
    y: f64,
    radius: f64,
    person: &Person,
) {
    let widget = widget.as_ref();
    cr.save().ok();
    cr.arc(x, y, radius, 0., std::f64::consts::TAU);
    cr.clip();
    let found = person
        .login
        .as_deref()
        .and_then(|login| picture(login, widget));
    if let Some(pixbuf) = found {
        let size = (radius * 2.).ceil() as i32;
        let scale = widget.scale_factor();
        if let Some(scaled) = pixbuf.scale_simple(size * scale, size * scale, InterpType::Bilinear)
        {
            cr.translate(x - radius, y - radius);
            cr.scale(1. / f64::from(scale), 1. / f64::from(scale));
            cr.set_source_pixbuf(&scaled, 0., 0.);
            let _ = cr.paint();
        }
    } else {
        let tone = COLORS[hash(&person.name) % COLORS.len()];
        if let Some(c) = widget.style_context().lookup_color(tone) {
            cr.set_source_rgba(c.red(), c.green(), c.blue(), 1.);
        }
        let _ = cr.paint();
        let text = initials(&person.name);
        cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        cr.set_font_size(radius * if text.chars().count() > 1 { 0.78 } else { 0.95 });
        if let Ok(extents) = cr.text_extents(&text) {
            cr.set_source_rgba(0.08, 0.07, 0.12, 0.9);
            cr.move_to(
                x - extents.width() / 2. - extents.x_bearing(),
                y - extents.height() / 2. - extents.y_bearing(),
            );
            let _ = cr.show_text(&text);
        }
    }
    cr.restore().ok();
}

/// A round picture of `person`, `size` pixels across.
pub fn avatar(person: Person, size: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_size_request(size, size);
    area.set_valign(gtk::Align::Center);
    area.set_halign(gtk::Align::Center);
    area.connect_draw(move |area, cr| {
        let r = f64::from(size) / 2.;
        draw(area, cr, r, r, r, &person);
        glib::Propagation::Stop
    });
    area
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_get_initials_and_logins() {
        assert_eq!(initials("Ryan Wong"), "RW");
        assert_eq!(initials("ada"), "A");
        assert_eq!(initials("mary-jane watson"), "MW");
        assert_eq!(initials(""), "?");
        let authors = HashMap::from([("ryan@example.com".to_owned(), "ryan".to_owned())]);
        assert_eq!(
            Person::author("Ryan", "Ryan@Example.com", &authors)
                .login
                .as_deref(),
            Some("ryan")
        );
        assert_eq!(
            Person::author("Bot", "9+bot@users.noreply.github.com", &authors)
                .login
                .as_deref(),
            Some("bot")
        );
        assert_eq!(Person::author("Anon", "a@b.c", &authors).login, None);
        assert!(valid("octo-cat") && !valid("../x") && !valid("a b") && !valid(""));
    }
}
