use crate::classify::{classify, dir_state, Cat, DirState};
use rayon::prelude::*;
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

const REPARSE: u32 = 0x400;
const HIDDEN_SYSTEM: u32 = 0x2 | 0x4;
const CLOUD_ONLY: u32 = 0x1000 | 0x40000 | 0x400000;

pub struct FileRec {
    pub path: Box<str>,
    pub size: u64,
    pub last_used: i64,
    pub cat: Cat,
}

#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    pub errors: AtomicU64,
    pub cancel: AtomicBool,
    pub current: Mutex<String>,
}

pub struct ScanResult {
    pub files: Vec<FileRec>,
    pub dirs: Vec<(Box<str>, u64, i64, i64)>,
    pub roots: Vec<Box<str>>,
}

struct Ctx<'a> {
    games: Vec<String>,
    files: Mutex<Vec<FileRec>>,
    dirs: Mutex<Vec<(Box<str>, u64, i64, i64)>>,
    p: &'a Progress,
}

pub fn used_bytes(drives: &[String]) -> u64 {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    drives
        .iter()
        .map(|d| {
            let w: Vec<u16> = d.encode_utf16().chain([0]).collect();
            let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
            let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut avail, &mut total, &mut free) };
            if ok != 0 { total.saturating_sub(free) } else { 0 }
        })
        .sum()
}

pub fn drives() -> Vec<String> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| format!("{}:\\", (b'A' + i) as char))
        .filter(|d| {
            let w: Vec<u16> = d.encode_utf16().chain([0]).collect();
            if unsafe { GetDriveTypeW(w.as_ptr()) } != 3 {
                return false;
            }
            let mut label = [0u16; 261];
            unsafe {
                GetVolumeInformationW(w.as_ptr(), label.as_mut_ptr(), 261, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0)
            };
            let label = String::from_utf16_lossy(&label).trim_end_matches('\0').to_lowercase();
            !label.contains("google drive")
        })
        .collect()
}

fn steam_libraries() -> Vec<String> {
    let mut out = vec![];
    for root in [r"C:\Program Files (x86)\Steam", r"C:\Program Files\Steam"] {
        let Ok(txt) = std::fs::read_to_string(format!(r"{root}\steamapps\libraryfolders.vdf")) else { continue };
        for line in txt.lines().filter(|l| l.contains("\"path\"")) {
            if let Some(v) = line.split('"').nth(3) {
                let mut p = v.replace("\\\\", "\\").to_lowercase();
                if !p.ends_with('\\') {
                    p.push('\\');
                }
                out.push(p);
            }
        }
    }
    out
}

pub fn scan(roots: &[String], p: &Progress) -> ScanResult {
    let ctx = Ctx { games: steam_libraries(), files: Mutex::new(vec![]), dirs: Mutex::new(vec![]), p };
    let pool = rayon::ThreadPoolBuilder::new().stack_size(64 << 20).build().expect("pool rayon");
    pool.install(|| {
        roots.par_iter().for_each(|r| {
            walk(r.clone(), r.to_lowercase(), DirState::Normal, &ctx);
        })
    });
    ScanResult {
        files: ctx.files.into_inner().unwrap(),
        dirs: ctx.dirs.into_inner().unwrap(),
        roots: roots.iter().map(|r| r.as_str().into()).collect(),
    }
}

pub fn last_used(md: &std::fs::Metadata) -> i64 {
    [md.accessed(), md.modified(), md.created()]
        .into_iter()
        .filter_map(|r| r.ok()?.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .max()
        .unwrap_or(i64::MAX)
}

fn walk(dir: String, lower: String, state: DirState, ctx: &Ctx) -> (u64, i64) {
    if ctx.p.cancel.load(Relaxed) {
        return (0, 0);
    }
    let Ok(rd) = std::fs::read_dir(Path::new(&dir)) else {
        ctx.p.errors.fetch_add(1, Relaxed);
        return (0, 0);
    };
    let mut direct = 0u64;
    let mut newest = 0i64;
    let mut subdirs = vec![];
    let mut recs = vec![];
    for e in rd.flatten() {
        let Ok(md) = e.metadata() else { continue };
        let attrs = md.file_attributes();
        let name = e.file_name().to_string_lossy().into_owned();
        let lname = name.to_lowercase();
        if md.is_dir() {
            if attrs & REPARSE != 0 {
                continue;
            }
            let child_lower = format!("{lower}{lname}\\");
            let st = dir_state(&child_lower, &lname, state, &ctx.games);
            if st != DirState::Ignore {
                subdirs.push((format!("{dir}{name}\\"), child_lower, st));
            }
            continue;
        }
        if attrs & CLOUD_ONLY != 0 {
            continue;
        }
        let size = md.len();
        direct += size;
        let used = last_used(&md);
        if used != i64::MAX {
            newest = newest.max(used);
        }
        if state == DirState::Normal && attrs & REPARSE == 0 {
            if let Some(cat) = classify(&format!("{lower}{lname}"), attrs & HIDDEN_SYSTEM == HIDDEN_SYSTEM) {
                recs.push(FileRec { path: format!("{dir}{name}").into(), size, last_used: used, cat });
            }
        }
    }
    ctx.p.files.fetch_add(recs.len() as u64, Relaxed);
    ctx.p.bytes.fetch_add(direct, Relaxed);
    if !recs.is_empty() {
        ctx.files.lock().unwrap().extend(recs);
    }
    if let Ok(mut c) = ctx.p.current.try_lock() {
        c.clone_from(&dir);
    }
    let (sub, sub_newest) = subdirs
        .into_par_iter()
        .map(|(d, l, s)| walk(d, l, s, ctx))
        .reduce(|| (0, 0), |a, b| (a.0 + b.0, a.1.max(b.1)));
    let total = direct + sub;
    let all = newest.max(sub_newest);
    ctx.dirs.lock().unwrap().push((dir.into(), total, newest, all));
    (total, all)
}

pub fn parent_dir(d: &str) -> Option<&str> {
    let t = d.strip_suffix('\\').unwrap_or(d);
    t.rfind('\\').map(|i| &d[..=i])
}

#[cfg(test)]
mod tests {
    #[test]
    fn parents() {
        assert_eq!(super::parent_dir("C:\\a\\b\\"), Some("C:\\a\\"));
        assert_eq!(super::parent_dir("C:\\a\\f.txt"), Some("C:\\a\\"));
        assert_eq!(super::parent_dir("C:\\"), None);
    }
}
