#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Cat {
    Temp,
    Cache,
    Logs,
    Installers,
    Downloads,
    Dev,
    Personal,
    Old,
}

impl Cat {
    pub const ALL: [Cat; 8] = [
        Cat::Temp, Cat::Cache, Cat::Logs, Cat::Installers,
        Cat::Downloads, Cat::Dev, Cat::Old, Cat::Personal,
    ];
    pub fn label(self) -> &'static str {
        self.label_in(crate::i18n::en())
    }
    pub fn label_in(self, en: bool) -> &'static str {
        let t = |fr, e| if en { e } else { fr };
        match self {
            Cat::Temp => t("Fichiers temporaires", "Temporary files"),
            Cat::Cache => t("Caches", "Caches"),
            Cat::Logs => t("Journaux & dumps", "Logs & dumps"),
            Cat::Installers => t("Installeurs téléchargés", "Downloaded installers"),
            Cat::Downloads => t("Vieux téléchargements", "Old downloads"),
            Cat::Dev => t("Artefacts de build", "Build artifacts"),
            Cat::Personal => t("Fichiers perso inutilisés", "Unused personal files"),
            Cat::Old => t("Autres fichiers inutilisés", "Other unused files"),
        }
    }
    pub fn is_junk(self) -> bool {
        matches!(self, Cat::Temp | Cat::Cache | Cat::Logs | Cat::Dev | Cat::Installers)
    }
    pub fn min_age(self) -> i64 {
        match self {
            Cat::Temp | Cat::Logs => 2,
            Cat::Cache => 7,
            Cat::Installers | Cat::Dev => 30,
            _ => 0,
        }
    }
    pub fn min_size(self) -> u64 {
        if self.is_junk() { 0 } else { 1 << 20 }
    }
    fn base_score(self) -> i32 {
        match self {
            Cat::Temp => 90,
            Cat::Logs => 85,
            Cat::Cache => 80,
            Cat::Installers => 75,
            Cat::Dev => 70,
            Cat::Downloads => 55,
            Cat::Old => 35,
            Cat::Personal => 10,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DirState {
    Normal,
    Protected,
    Ignore,
}

const GAME_DIRS: &[&str] = &[
    "steamapps", "steamlibrary", "steam", "epic games", "xboxgames", "riot games", "gog games",
    "gog galaxy", "ubisoft game launcher", "ubisoft", "battle.net", "ea games", "origin games",
    "electronic arts", "rockstar games", "roblox", ".minecraft", "minecraft launcher", "itch",
];

const PROTECTED: &[&str] = &[
    ":\\windows\\", ":\\program files\\", ":\\program files (x86)\\", ":\\programdata\\",
    ":\\system volume information\\", ":\\recovery\\", ":\\boot\\", ":\\efi\\", ":\\$winreagent\\",
    ":\\$windows.~bt\\", ":\\$windows.~ws\\", ":\\windows.old\\", ":\\config.msi\\",
    ":\\users\\default\\", ":\\users\\public\\",
    "\\onedrive", "\\dropbox\\", "\\google drive\\", "\\my drive\\", "\\mon drive\\", "\\icloud",
    "\\nextcloud\\", "\\mega\\", "\\pcloud",
];

const EXCEPTIONS: &[&str] = &[
    ":\\windows\\temp\\", ":\\windows\\softwaredistribution\\download\\", ":\\windows\\logs\\",
    ":\\windows\\minidump\\", ":\\programdata\\microsoft\\windows\\wer\\",
];

pub fn dir_state(p: &str, name: &str, parent: DirState, extra_games: &[String]) -> DirState {
    if name == "$recycle.bin" || GAME_DIRS.contains(&name) || extra_games.iter().any(|g| p.starts_with(g.as_str())) {
        return DirState::Ignore;
    }
    if EXCEPTIONS.iter().any(|e| p.contains(e)) {
        return DirState::Normal;
    }
    if PROTECTED.iter().any(|e| p.contains(e)) {
        return DirState::Protected;
    }
    parent
}

const INSTALLER_EXT: &[&str] = &["exe", "msi", "msix", "msixbundle", "appx", "appxbundle"];
const PERSONAL_EXT: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "txt", "md", "rtf", "csv",
    "jpg", "jpeg", "png", "gif", "bmp", "heic", "webp", "raw", "cr2", "nef", "psd", "svg",
    "mp4", "mkv", "avi", "mov", "wmv", "webm", "mp3", "flac", "wav", "ogg", "m4a",
    "rs", "py", "js", "ts", "cs", "cpp", "c", "h", "java", "go", "html", "css", "blend", "kra",
];
const SYS_EXT: &[&str] = &["exe", "dll", "sys", "drv", "ocx", "efi", "mui", "cat", "inf"];
const SENSITIVE_EXT: &[&str] = &[
    "kdbx", "kdb", "pem", "ppk", "key", "pfx", "p12", "crt", "cer", "gpg", "asc", "kbx", "ovpn",
    "wallet", "pst", "ost", "sav", "vhd", "vhdx", "vmdk", "vdi", "qcow2", "db", "sqlite", "bak",
];
const SENSITIVE_MARKERS: &[&str] = &[
    "\\.git\\", "\\.ssh\\", "\\.gnupg\\", "\\.aws\\", "\\.azure\\", "\\.kube\\", "\\.docker\\",
    "\\saved games\\", "\\saves\\", "\\savegames\\", "\\backup", "\\sauvegarde", "\\.venv\\",
];
const MANAGED_AREAS: &[&str] = &[
    "\\appdata\\", ":\\windows\\", ":\\programdata\\", "\\.nuget\\", "\\.cargo\\", "\\.gradle\\", "\\.npm\\",
];

const BROWSER_DIRS: &[&str] = &[
    "\\google\\chrome", "\\microsoft\\edge", "\\bravesoftware\\", "\\mozilla\\firefox\\", "\\opera software\\",
    "\\vivaldi\\", "\\chromium\\", "\\yandex\\yandexbrowser\\", "\\librewolf\\", "\\waterfox\\",
    "\\thorium\\", "\\zen\\", "\\floorp\\", "\\the browser company\\", "\\packages\\thebrowsercompany",
    "\\inetcache\\",
];

const CACHE_MARKERS: &[&str] = &[
    "\\dxcache\\", "\\glcache\\", "\\d3dscache\\", "\\npm-cache\\", "\\_cacache\\", "\\pip\\cache\\",
    "\\.nuget\\packages\\", "\\.cargo\\registry\\cache\\", "\\yarn\\cache\\", "\\pnpm-store\\",
    "\\softwaredistribution\\download\\",
];
const SYSTEM_TEMP: &[&str] = &["\\appdata\\local\\temp\\", ":\\windows\\temp\\"];
const SYSTEM_LOGS: &[&str] = &["\\appdata\\local\\crashdumps\\", "\\microsoft\\windows\\wer\\", ":\\windows\\logs\\", ":\\windows\\minidump\\"];
const DEV_MARKERS: &[&str] = &[
    "\\node_modules\\", "\\__pycache__\\", "\\.pytest_cache\\", "\\target\\debug\\",
    "\\target\\release\\", "\\.next\\cache\\", "\\.mypy_cache\\",
];

pub fn classify(p: &str, hidden_system: bool) -> Option<Cat> {
    if hidden_system {
        return None;
    }
    let name = p.rsplit('\\').next().unwrap_or(p);
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    if SENSITIVE_EXT.contains(&ext) || SENSITIVE_MARKERS.iter().any(|m| p.contains(m)) {
        return None;
    }
    if BROWSER_DIRS.iter().any(|m| p.contains(m)) {
        return None;
    }
    if DEV_MARKERS.iter().any(|m| p.contains(m)) {
        return Some(Cat::Dev);
    }
    if MANAGED_AREAS.iter().any(|m| p.contains(m)) {
        if SYSTEM_TEMP.iter().any(|m| p.contains(m)) {
            return Some(Cat::Temp);
        }
        if CACHE_MARKERS.iter().any(|m| p.contains(m)) {
            return Some(Cat::Cache);
        }
        if SYSTEM_LOGS.iter().any(|m| p.contains(m)) {
            return Some(Cat::Logs);
        }
        return None;
    }
    let dir = &p[..p.len() - name.len()];
    if dir.contains("\\downloads\\") || dir.contains("\\téléchargements\\") {
        let top = dir.ends_with("\\downloads\\") || dir.ends_with("\\téléchargements\\");
        return Some(if top && INSTALLER_EXT.contains(&ext) { Cat::Installers } else { Cat::Downloads });
    }
    if SYS_EXT.contains(&ext) {
        return None;
    }
    if PERSONAL_EXT.contains(&ext) {
        return Some(Cat::Personal);
    }
    Some(Cat::Old)
}

pub fn dev_root(lower: &str) -> Option<usize> {
    DEV_MARKERS.iter().filter_map(|m| lower.find(m)).min().map(|i| i + 1)
}

pub fn score(cat: Cat, age_days: i64) -> u8 {
    let mut s = cat.base_score();
    s += match age_days {
        d if d > 730 => 10,
        d if d > 365 => 6,
        d if d > 90 => 3,
        _ => 0,
    };
    if cat.is_junk() && age_days < 2 {
        s -= 40;
    }
    s.clamp(0, 100) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rules() {
        assert_eq!(classify("c:\\users\\a\\appdata\\local\\temp\\x.dat", false), Some(Cat::Temp));
        assert_eq!(classify("c:\\users\\a\\appdata\\roaming\\app\\settings.json", false), None);
        assert_eq!(classify("c:\\users\\a\\downloads\\setup.exe", false), Some(Cat::Installers));
        assert_eq!(classify("c:\\users\\a\\downloads\\app\\app.exe", false), Some(Cat::Downloads));
        assert_eq!(classify("c:\\users\\a\\documents\\cv.pdf", false), Some(Cat::Personal));
        assert_eq!(classify("d:\\proj\\node_modules\\x\\i.js", false), Some(Cat::Dev));
        assert_eq!(classify("c:\\users\\a\\appdata\\local\\google\\chrome\\user data\\default\\cache\\cache_data\\f_1", false), None);
        assert_eq!(classify("c:\\users\\a\\appdata\\local\\mozilla\\firefox\\profiles\\x.default\\cache2\\entries\\ab", false), None);
        assert_eq!(classify("c:\\users\\a\\appdata\\roaming\\discord\\cache\\cache_data\\f_1", false), None);
        assert_eq!(classify("c:\\users\\a\\appdata\\roaming\\spotify\\temp\\x.tmp", false), None);
        assert_eq!(classify("c:\\users\\a\\appdata\\local\\nvidia\\dxcache\\a.nvph", false), Some(Cat::Cache));
        assert_eq!(classify("c:\\tools\\app.exe", false), None);
        assert_eq!(classify("d:\\projets\\temp\\maquette.psd", false), Some(Cat::Personal));
        assert_eq!(classify("d:\\projets\\cache\\x.bin", false), Some(Cat::Old));
        assert_eq!(classify("c:\\users\\a\\downloads\\photos.zip", false), Some(Cat::Downloads));
        assert_eq!(classify("c:\\users\\a\\documents\\pass.kdbx", false), None);
        assert_eq!(classify("c:\\users\\a\\.ssh\\id_rsa", false), None);
        assert_eq!(classify("d:\\code\\proj\\.git\\objects\\ab\\cd", false), None);
        assert_eq!(classify("c:\\users\\a\\appdata\\local\\app\\app.log", false), None);
        assert_eq!(classify("c:\\users\\a\\appdata\\local\\crashdumps\\app.dmp", false), Some(Cat::Logs));
        assert_eq!(dir_state("c:\\users\\a\\dropbox\\", "dropbox", DirState::Normal, &[]), DirState::Protected);
        assert_eq!(classify("c:\\x\\y.log", true), None);
        let n = DirState::Normal;
        assert_eq!(dir_state("c:\\windows\\", "windows", n, &[]), DirState::Protected);
        assert_eq!(dir_state("c:\\windows\\temp\\", "temp", DirState::Protected, &[]), DirState::Normal);
        assert_eq!(dir_state("c:\\$recycle.bin\\", "$recycle.bin", n, &[]), DirState::Ignore);
        assert_eq!(dev_root("d:\\proj\\target\\release\\x.rlib"), Some(8));
        assert_eq!(dir_state("d:\\steamlibrary\\", "steamlibrary", n, &[]), DirState::Ignore);
        assert_eq!(dir_state("e:\\jeux\\", "jeux", n, &["e:\\jeux\\".into()]), DirState::Ignore);
        assert!(score(Cat::Temp, 0) < score(Cat::Temp, 30));
        assert!(score(Cat::Personal, 1000) < 50);
    }
}
