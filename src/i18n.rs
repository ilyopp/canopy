use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static EN: AtomicBool = AtomicBool::new(false);

pub fn en() -> bool {
    EN.load(Relaxed)
}

pub fn t(fr: &'static str, en: &'static str) -> &'static str {
    if self::en() { en } else { fr }
}

#[macro_export]
macro_rules! tf {
    ($fr:literal, $en:literal $(, $a:expr)* $(,)?) => {
        if $crate::i18n::en() { format!($en $(, $a)*) } else { format!($fr $(, $a)*) }
    };
}

fn path() -> std::path::PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    std::path::Path::new(&base).join("Canopy").join("lang.txt")
}

pub fn init() {
    let saved = std::fs::read_to_string(path()).ok();
    let en = saved.as_deref().map(str::trim) != Some("fr");
    EN.store(en, Relaxed);
}

pub fn set_en(en: bool) {
    EN.store(en, Relaxed);
    let p = path();
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let _ = std::fs::write(p, if en { "en" } else { "fr" });
}
