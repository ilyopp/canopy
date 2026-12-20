#![windows_subsystem = "windows"]
#[macro_use]
mod i18n;
mod classify;
mod llm;
mod model;
mod scan;
mod update;

use classify::Cat;
use eframe::egui::{self, Color32, RichText};
use egui_extras::{Column, TableBuilder};
use egui_phosphor::regular as ic;
use i18n::t;
use model::{Model, Sample};
use rayon::prelude::*;
use scan::{parent_dir, FileRec, Progress};
use std::collections::HashMap;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

const DAY: i64 = 86_400;
const SHARED_DIRS: &[&str] = &["\\appdata\\local\\temp", ":\\windows\\temp", "\\downloads", "\\téléchargements"];
const LLM_FOLDERS: usize = 30;
const GREEN: Color32 = Color32::from_rgb(80, 200, 120);
const ORANGE: Color32 = Color32::from_rgb(230, 180, 60);
const RED: Color32 = Color32::from_rgb(230, 90, 80);

fn human(b: u64) -> String {
    human_in(b, i18n::en())
}

fn human_in(b: u64, en: bool) -> String {
    let u = if en { ["B", "KB", "MB", "GB", "TB"] } else { ["o", "Ko", "Mo", "Go", "To"] };
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 4 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{b} {}", u[0]) } else { format!("{v:.1} {}", u[i]) }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

fn verdict_label(v: &str) -> &'static str {
    match v {
        "delete" => t("supprimer", "delete"),
        "keep" => t("garder", "keep"),
        _ => t("vérifier", "review"),
    }
}

struct Data {
    files: Vec<FileRec>,
    idle: Vec<i64>,
    deleted: Vec<bool>,
    sel: Vec<bool>,
    dir_total: HashMap<Box<str>, u64>,
    children: HashMap<Box<str>, Vec<Box<str>>>,
    roots: Vec<Box<str>>,
    reclaim: HashMap<Box<str>, u64>,
    cat_sizes: HashMap<Cat, (u64, usize)>,
    rows: Vec<usize>,
    scores: Vec<u8>,
    now: i64,
}

impl Data {
    fn build(r: scan::ScanResult) -> Self {
        let mut children: HashMap<Box<str>, Vec<Box<str>>> = HashMap::new();
        for (d, ..) in &r.dirs {
            if let Some(p) = parent_dir(d) {
                children.entry(p.into()).or_default().push(d.clone());
            }
        }
        let n = r.files.len();
        let now = now();
        let dir_own: HashMap<&str, i64> = r.dirs.iter().map(|(d, _, own, _)| (&**d, *own)).collect();
        let dir_tree: HashMap<&str, i64> = r.dirs.iter().map(|(d, _, _, all)| (&**d, *all)).collect();
        let idle = r
            .files
            .iter()
            .map(|f| {
                let lower = f.path.to_lowercase();
                let dev = (f.cat == Cat::Dev)
                    .then(|| classify::dev_root(&lower))
                    .flatten()
                    .filter(|&i| lower.len() == f.path.len() && f.path.is_char_boundary(i))
                    .map(|i| &f.path[..i]);
                let shared = lower.rsplit_once('\\').is_some_and(|(d, _)| SHARED_DIRS.iter().any(|s| d.ends_with(s)));
                let newest = match (shared, dev) {
                    (true, _) => None,
                    (false, Some(root)) => dir_tree.get(root).copied(),
                    (false, None) => parent_dir(&f.path).and_then(|k| dir_own.get(k)).copied(),
                };
                let newest = newest.unwrap_or(f.last_used).max(f.last_used);
                (now - newest).max(0) / DAY
            })
            .collect();
        let dir_total = r.dirs.iter().map(|(d, s, ..)| (d.clone(), *s)).collect();
        Data {
            idle,
            files: r.files,
            deleted: vec![false; n],
            sel: vec![false; n],
            dir_total,
            children,
            roots: r.roots,
            reclaim: HashMap::new(),
            cat_sizes: HashMap::new(),
            rows: vec![],
            scores: vec![0; n],
            now,
        }
    }
    fn age(&self, i: usize) -> i64 {
        (self.now - self.files[i].last_used).max(0) / DAY
    }
    fn candidate(&self, i: usize, threshold: i64) -> bool {
        let (f, age, idle) = (&self.files[i], self.age(i), self.idle[i]);
        if self.deleted[i] || f.size < f.cat.min_size() || age < f.cat.min_age() {
            return false;
        }
        match f.cat {
            c if c.is_junk() => idle >= c.min_age(),
            _ => age >= threshold && idle >= threshold,
        }
    }
    fn score(&self, i: usize) -> u8 {
        self.scores[i]
    }
    fn sample(&self, i: usize) -> Sample<'_> {
        let f = &self.files[i];
        Sample { path: &f.path, cat: f.cat, age_days: self.age(i) }
    }
    fn rescore(&mut self, m: &Model) {
        self.scores = (0..self.files.len()).into_par_iter().map(|i| m.predict(&self.sample(i))).collect();
    }
    fn recompute_reclaim(&mut self, threshold: i64) {
        self.reclaim.clear();
        self.cat_sizes.clear();
        for i in 0..self.files.len() {
            if !self.candidate(i, threshold) {
                continue;
            }
            let f = &self.files[i];
            let e = self.cat_sizes.entry(f.cat).or_default();
            e.0 += f.size;
            e.1 += 1;
            let mut p = parent_dir(&f.path);
            while let Some(d) = p {
                *self.reclaim.entry(d.into()).or_default() += f.size;
                p = parent_dir(d);
            }
        }
    }
}

#[derive(Clone, PartialEq)]
enum LlmPhase {
    Idle,
    Prep,
    Download,
    Load,
    Analyze(usize, usize, String),
}

enum LlmMsg {
    Phase(LlmPhase),
    Verdict(String, String, String),
    Done(String),
}

#[derive(PartialEq)]
enum Tab {
    Files,
    Folders,
    Ai,
}

enum Upd {
    Idle,
    Checking(bool),
    UpToDate,
    Available(update::Release),
    Downloading(update::Release),
    Error(String),
}

enum UpdMsg {
    Found(Option<update::Release>),
    Ready(std::path::PathBuf),
    Failed(String),
}

struct App {
    data: Option<Data>,
    progress: Arc<Progress>,
    scan_rx: Option<Receiver<Data>>,
    scan_started: std::time::Instant,
    scan_total: u64,
    threshold: i64,
    cat_filter: Option<Cat>,
    search: String,
    min_score: u8,
    tab: Tab,
    cur_dir: Option<Box<str>>,
    confirm: bool,
    del_rx: Option<Receiver<(Vec<usize>, usize)>>,
    del_progress: Arc<Progress>,
    del_total: usize,
    model: Model,
    load_err: Option<String>,
    llm: Arc<std::sync::Mutex<Option<llm::Llm>>>,
    llm_rx: Option<Receiver<LlmMsg>>,
    llm_cancel: Arc<std::sync::atomic::AtomicBool>,
    llm_phase: LlmPhase,
    llm_en: bool,
    llm_status: String,
    llm_out: Vec<(String, String, String)>,
    status: String,
    dirty: bool,
    upd: Upd,
    upd_rx: Option<Receiver<UpdMsg>>,
    auto_update: bool,
}

impl App {
    fn new() -> Self {
        let (model, load_err) = match Model::load() {
            Ok(m) => (m, None),
            Err(e) => (Model::default(), Some(e)),
        };
        let mut a = App {
            data: None,
            progress: Arc::default(),
            scan_rx: None,
            scan_started: std::time::Instant::now(),
            scan_total: 1,
            threshold: 365,
            cat_filter: None,
            search: String::new(),
            min_score: 0,
            tab: Tab::Files,
            cur_dir: None,
            confirm: false,
            del_rx: None,
            del_progress: Arc::default(),
            del_total: 0,
            model,
            load_err,
            llm: Arc::default(),
            llm_rx: None,
            llm_cancel: Arc::default(),
            llm_phase: LlmPhase::Idle,
            llm_en: false,
            llm_status: String::new(),
            llm_out: vec![],
            status: String::new(),
            dirty: false,
            upd: Upd::Idle,
            upd_rx: None,
            auto_update: update::auto(),
        };
        a.start_scan();
        if a.auto_update {
            a.check_update(false);
        }
        a
    }

    fn check_update(&mut self, manual: bool) {
        if self.upd_rx.is_some() {
            return;
        }
        self.upd = Upd::Checking(manual);
        let (tx, rx) = channel();
        self.upd_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(match update::latest() {
                Ok(r) => UpdMsg::Found(update::newer(&r.version, update::VERSION).then_some(r)),
                Err(e) => UpdMsg::Failed(e),
            });
        });
    }

    fn download_update(&mut self, r: update::Release) {
        self.upd = Upd::Downloading(r.clone());
        let (tx, rx) = channel();
        self.upd_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(match update::download(&r) {
                Ok(p) => UpdMsg::Ready(p),
                Err(e) => UpdMsg::Failed(e),
            });
        });
    }

    fn poll_update(&mut self) {
        let Some(rx) = &self.upd_rx else { return };
        let msg = match rx.try_recv() {
            Ok(m) => m,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => UpdMsg::Failed(t("la vérification s'est arrêtée", "the check stopped").into()),
        };
        self.upd_rx = None;
        let manual = !matches!(self.upd, Upd::Checking(false));
        self.upd = match msg {
            UpdMsg::Found(Some(r)) => Upd::Available(r),
            UpdMsg::Found(None) if manual => Upd::UpToDate,
            UpdMsg::Ready(p) => match update::install(&p, i18n::en()) {
                Ok(()) => std::process::exit(0),
                Err(e) => Upd::Error(e),
            },
            UpdMsg::Failed(e) if manual => Upd::Error(e),
            _ => Upd::Idle,
        };
    }

    fn start_scan(&mut self) {
        let p = Arc::new(Progress::default());
        self.progress = p.clone();
        self.data = None;
        self.scan_started = std::time::Instant::now();
        let drives = scan::drives();
        self.scan_total = scan::used_bytes(&drives).max(1);
        let (tx, rx) = channel();
        self.scan_rx = Some(rx);
        std::thread::spawn(move || {
            let r = scan::scan(&drives, &p);
            let _ = tx.send(Data::build(r));
        });
    }

    fn refilter(&mut self) {
        let Some(d) = &mut self.data else { return };
        let q = self.search.to_lowercase();
        let mut rows: Vec<usize> = (0..d.files.len())
            .filter(|&i| {
                d.candidate(i, self.threshold)
                    && self.cat_filter.is_none_or(|c| d.files[i].cat == c)
                    && d.score(i) >= self.min_score
                    && (q.is_empty() || d.files[i].path.to_lowercase().contains(&q))
            })
            .collect();
        rows.sort_unstable_by_key(|&i| std::cmp::Reverse(d.files[i].size));
        d.rows = rows;
    }

    fn selection(&self) -> (usize, u64) {
        let Some(d) = &self.data else { return (0, 0) };
        (0..d.files.len()).filter(|&i| d.sel[i] && d.candidate(i, self.threshold)).fold((0, 0), |(n, s), i| (n + 1, s + d.files[i].size))
    }

    fn delete_selected(&mut self) {
        let Some(d) = &self.data else { return };
        let items: Vec<(usize, String, i64, u64)> = (0..d.files.len())
            .filter(|&i| d.sel[i] && d.candidate(i, self.threshold))
            .map(|i| {
                let c = d.files[i].cat;
                let req = if c.is_junk() { c.min_age() } else { self.threshold.max(c.min_age()) };
                (i, d.files[i].path.to_string(), req, d.files[i].size)
            })
            .collect();
        let p = Arc::new(Progress::default());
        self.del_progress = p.clone();
        self.del_total = items.len();
        let (tx, rx) = channel();
        self.del_rx = Some(rx);
        std::thread::spawn(move || {
            let mut ok = vec![];
            let mut fails = 0;
            let set_current = |s: &str| {
                if let Ok(mut c) = p.current.lock() {
                    c.clear();
                    c.push_str(s);
                }
            };
            for x in &items {
                if p.cancel.load(Relaxed) {
                    break;
                }
                set_current(&x.1);
                let unused = current_last_used(&x.1).is_none_or(|t| (now() - t) / DAY >= x.2);
                if unused && (trash::delete(&x.1).is_ok() || !std::path::Path::new(&x.1).exists()) {
                    ok.push(x.0);
                    p.bytes.fetch_add(x.3, Relaxed);
                } else {
                    fails += 1;
                }
                p.files.fetch_add(1, Relaxed);
            }
            let _ = tx.send((ok, fails));
        });
    }

    fn select_where(&mut self, f: impl Fn(&Data, usize) -> bool, on: bool) {
        let t = self.threshold;
        let Some(d) = &mut self.data else { return };
        for i in 0..d.files.len() {
            if d.candidate(i, t) && f(d, i) {
                d.sel[i] = on;
            }
        }
    }

    fn learn(&mut self, idx: &[usize], delete: bool) {
        let Some(d) = &self.data else { return };
        let step = (idx.len() / 5000).max(1);
        let batch: Vec<(Sample, bool)> = idx.iter().step_by(step).map(|&i| (d.sample(i), delete)).collect();
        self.model.train(&batch);
        self.model.examples += idx.len() as u64;
        if delete {
            for &i in idx {
                self.model.kept.remove(&*d.files[i].path);
            }
        }
        if let Err(e) = self.model.save() {
            self.status = tf!("IA : impossible d'enregistrer l'apprentissage ({e}).", "AI: could not save what it learned ({e}).");
        }
        if let Some(d) = &mut self.data {
            d.rescore(&self.model);
        }
        self.dirty = true;
    }

    fn keep_selected(&mut self) {
        let t = self.threshold;
        let Some(d) = &mut self.data else { return };
        let idx: Vec<usize> = (0..d.files.len()).filter(|&i| d.sel[i] && d.candidate(i, t)).collect();
        for &i in &idx {
            d.sel[i] = false;
            d.deleted[i] = true;
            self.model.kept.insert(d.files[i].path.to_string());
        }
        let n = idx.len();
        self.status = tf!("{n} fichiers gardés : l'IA s'en souviendra.", "{n} files kept: the AI will remember.");
        self.learn(&idx, false);
    }

    fn vkey(&self, p: &str) -> String {
        format!("v3|{}|{p}", if self.llm_en { "en" } else { "fr" })
    }

    fn poll(&mut self) {
        use std::sync::mpsc::TryRecvError::{Disconnected, Empty};
        if let Some(rx) = &self.scan_rx {
            let mut done = true;
            match rx.try_recv() {
                Ok(mut d) => {
                    for i in 0..d.files.len() {
                        d.deleted[i] = self.model.kept.contains(&*d.files[i].path);
                    }
                    d.rescore(&self.model);
                    let (s, n, e) = (self.scan_started.elapsed().as_secs_f32(), d.files.len(), self.progress.errors.load(Relaxed));
                    self.status = tf!(
                        "Scan terminé en {s:.0} s — {n} fichiers analysés, {e} dossiers illisibles (relance en admin pour tout voir).",
                        "Scan finished in {s:.0} s — {n} files analysed, {e} unreadable folders (restart as admin to see everything)."
                    );
                    self.data = Some(d);
                    self.dirty = true;
                }
                Err(Disconnected) => self.status = t("Le scan a échoué.", "The scan failed.").into(),
                Err(Empty) => done = false,
            }
            if done {
                self.scan_rx = None;
            }
        }
        if let Some(rx) = &self.del_rx {
            match rx.try_recv() {
                Ok((ok, fails)) => {
                    if let Some(d) = self.data.as_mut() {
                        let freed = human(ok.iter().map(|&i| d.files[i].size).sum());
                        for &i in &ok {
                            d.deleted[i] = true;
                            d.sel[i] = false;
                        }
                        self.status = tf!(
                            "{freed} libérés (corbeille). {fails} fichiers ignorés : en cours d'utilisation, réutilisés depuis le scan ou refusés.",
                            "{freed} freed (Recycle Bin). {fails} files skipped: in use, used since the scan, or refused."
                        );
                    }
                    self.del_rx = None;
                    if !ok.is_empty() {
                        self.learn(&ok, true);
                    }
                }
                Err(Disconnected) => {
                    self.status = t("La suppression s'est interrompue : relance un scan.", "Deletion stopped unexpectedly: run a new scan.").into();
                    self.del_rx = None;
                }
                Err(Empty) => {}
            }
        }
        if let Some(rx) = &self.llm_rx {
            let mut done = false;
            let mut verdicts = vec![];
            loop {
                match rx.try_recv() {
                    Ok(LlmMsg::Phase(ph)) => self.llm_phase = ph,
                    Ok(LlmMsg::Verdict(p, v, r)) => verdicts.push((p, v, r)),
                    Ok(LlmMsg::Done(e)) => {
                        self.llm_status = e;
                        done = true;
                    }
                    Err(Disconnected) => {
                        if !done {
                            self.llm_status = t("L'analyse IA s'est arrêtée brutalement.", "The AI analysis stopped unexpectedly.").into();
                        }
                        done = true;
                        break;
                    }
                    Err(Empty) => break,
                }
            }
            let before = self.llm_out.len();
            for (p, v, r) in verdicts {
                let k = self.vkey(&p);
                self.model.verdicts.insert(k, (v.clone(), r.clone()));
                self.llm_out.push((p, v, r));
            }
            let changed = done || self.llm_out.len() > before;
            if done {
                self.llm_rx = None;
                self.llm_phase = LlmPhase::Idle;
                if self.llm_status.is_empty() {
                    let n = self.llm_out.len();
                    self.llm_status = tf!("Analyse terminée : {n} dossiers jugés.", "Analysis finished: {n} folders reviewed.");
                }
            }
            if changed {
                if let Err(e) = self.model.save() {
                    self.llm_status = tf!("IA : impossible d'enregistrer les verdicts ({e}).", "AI: could not save the verdicts ({e}).");
                }
            }
        }
        self.finish_poll();
    }

    fn start_llm(&mut self) {
        self.llm_en = i18n::en();
        let Some(d) = &self.data else { return };
        struct G { size: u64, ages: Vec<i64>, idle: i64, exts: HashMap<String, usize>, cats: HashMap<Cat, u64>, names: Vec<String>, junk: bool }
        let mut groups: HashMap<&str, G> = HashMap::new();
        for i in 0..d.files.len() {
            if !d.candidate(i, self.threshold) {
                continue;
            }
            let f = &d.files[i];
            let Some(p) = parent_dir(&f.path) else { continue };
            let g = groups.entry(p).or_insert(G { size: 0, ages: vec![], idle: i64::MAX, exts: HashMap::new(), cats: HashMap::new(), names: vec![], junk: true });
            g.size += f.size;
            g.ages.push(d.age(i));
            g.idle = g.idle.min(d.idle[i]);
            let ext = f.path.rsplit_once('.').filter(|(_, e)| !e.contains('\\')).map_or(String::new(), |(_, e)| e.to_lowercase());
            *g.exts.entry(ext).or_default() += 1;
            *g.cats.entry(f.cat).or_default() += f.size;
            g.junk &= f.cat.is_junk();
            if g.names.len() < 4 {
                g.names.push(f.path[p.len()..].to_string());
            }
        }
        let mut v: Vec<_> = groups.into_iter().collect();
        v.sort_unstable_by_key(|(_, g)| std::cmp::Reverse(g.size));
        let mut out = vec![];
        let mut todo = vec![];
        for (p, mut g) in v.into_iter() {
            let cat = *g.cats.iter().max_by_key(|x| x.1).map(|x| x.0).unwrap_or(&Cat::Old);
            if out.len() + todo.len() >= LLM_FOLDERS {
                break;
            }
            if let Some((verdict, reason)) = self.model.verdicts.get(&self.vkey(p)) {
                out.push((p.to_string(), llm::guard(verdict.clone(), g.junk && g.idle >= 7), reason.clone()));
                continue;
            }
            g.ages.sort_unstable();
            let mut exts: Vec<_> = g.exts.into_iter().collect();
            exts.sort_unstable_by_key(|(_, n)| std::cmp::Reverse(*n));
            let types: Vec<String> = exts.iter().take(3).map(|(e, n)| if e.is_empty() { format!("no extension x{n}") } else { format!(".{e} x{n}") }).collect();
            let total = human_in(d.dir_total.get(p).copied().unwrap_or(g.size), true);
            let desc = format!(
                "Folder {p} | {} | {} to free, folder holds {total} | {} files, median unused {} d | folder last used {} d ago | types: {} | e.g. {}",
                cat.label_in(true), human_in(g.size, true), g.ages.len(), g.ages[g.ages.len() / 2], g.idle, types.join(", "), g.names.join(", ")
            );
            todo.push((p.to_string(), desc, g.junk && g.idle >= 7));
        }
        self.llm_out = out;
        if todo.is_empty() {
            let n = self.llm_out.len();
            self.llm_status = tf!("{n} dossiers, tous déjà jugés (verdicts mémorisés).", "{n} folders, all already reviewed (saved verdicts).");
            return;
        }
        let (tx, rx) = channel();
        self.llm_rx = Some(rx);
        self.llm_status.clear();
        self.llm_phase = LlmPhase::Prep;
        let (llm, cancel, english) = (self.llm.clone(), self.llm_cancel.clone(), self.llm_en);
        cancel.store(false, Relaxed);
        std::thread::spawn(move || {
            let mut slot = llm.lock().unwrap_or_else(|p| p.into_inner());
            if slot.is_none() {
                let dir = match llm::find_model() {
                    Some(d) => d,
                    None => {
                        let _ = tx.send(LlmMsg::Phase(LlmPhase::Download));
                        match llm::download() {
                            Ok(d) => d,
                            Err(e) => return drop(tx.send(LlmMsg::Done(tf!("Téléchargement impossible : {e}", "Download failed: {e}")))),
                        }
                    }
                };
                let _ = tx.send(LlmMsg::Phase(LlmPhase::Load));
                match llm::Llm::load(&dir) {
                    Ok(l) => *slot = Some(l),
                    Err(e) => return drop(tx.send(LlmMsg::Done(tf!("Chargement impossible : {e}", "Could not load the model: {e}")))),
                }
            }
            let l = slot.as_ref().unwrap();
            let n = todo.len();
            for (i, (p, desc, junk)) in todo.into_iter().enumerate() {
                if cancel.load(Relaxed) {
                    return drop(tx.send(LlmMsg::Done(t("Analyse arrêtée.", "Analysis stopped.").into())));
                }
                let _ = tx.send(LlmMsg::Phase(LlmPhase::Analyze(i + 1, n, p.clone())));
                match l.judge(&desc, !english) {
                    Ok((v, r)) => drop(tx.send(LlmMsg::Verdict(p, llm::guard(v, junk), r))),
                    Err(e) => return drop(tx.send(LlmMsg::Done(tf!("Erreur du modèle : {e}", "Model error: {e}")))),
                }
            }
            let _ = tx.send(LlmMsg::Done(String::new()));
        });
    }

    fn finish_poll(&mut self) {
        if self.dirty {
            let t = self.threshold;
            if let Some(d) = &mut self.data {
                d.recompute_reclaim(t);
            }
            self.refilter();
            self.dirty = false;
        }
    }

    fn update_popup(&mut self, ctx: &egui::Context) {
        let mut next = None;
        match &self.upd {
            Upd::Idle | Upd::Checking(false) => {}
            Upd::Checking(true) => popup(ctx, "update", t("Recherche de mises à jour", "Checking for updates"), |ui| {
                bar(ui, None, 22.0, false);
                ui.add_space(6.0);
                ui.label(format!("Canopy {}", update::VERSION));
            }),
            Upd::UpToDate => popup(ctx, "update", t("Mises à jour", "Updates"), |ui| {
                ui.label(tf!("Canopy est à jour (version {}).", "Canopy is up to date (version {}).", update::VERSION));
                ui.add_space(6.0);
                ui.vertical_centered(|ui| {
                    if ui.button("OK").clicked() {
                        next = Some(Upd::Idle);
                    }
                });
            }),
            Upd::Available(r) => popup(ctx, "update", t("Mise à jour disponible", "Update available"), |ui| {
                let (v, size) = (&r.version, human(r.size));
                ui.label(RichText::new(tf!("Version {v} ({size})", "Version {v} ({size})")).strong());
                ui.label(RichText::new(tf!("Version installée : {}", "Installed version: {}", update::VERSION)).weak());
                if !r.notes.trim().is_empty() {
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                        ui.label(r.notes.trim());
                    });
                }
                ui.add_space(8.0);
                ui.vertical_centered(|ui| {
                    ui.horizontal(|ui| {
                        if ui.button(format!("{} {}", ic::DOWNLOAD_SIMPLE, t("Installer et redémarrer", "Install and restart"))).clicked() {
                            next = Some(Upd::Downloading(r.clone()));
                        }
                        if ui.button(t("Plus tard", "Later")).clicked() {
                            next = Some(Upd::Idle);
                        }
                    });
                });
            }),
            Upd::Downloading(r) => popup(ctx, "update", t("Téléchargement de la mise à jour", "Downloading the update"), |ui| {
                let got = std::fs::metadata(update::part_path(r)).map(|m| m.len()).unwrap_or(0);
                let f = (got > 0 && r.size > 0).then(|| got as f32 / r.size as f32);
                bar(ui, f, 22.0, f.is_some());
                ui.add_space(6.0);
                let (a, b, v) = (human(got), human(r.size), &r.version);
                ui.label(tf!("Canopy {v} — {a} sur {b}", "Canopy {v} — {a} of {b}"));
                ui.label(RichText::new(t("Canopy redémarrera tout seul une fois la mise à jour installée.", "Canopy restarts on its own once the update is installed.")).small().weak());
                ctx.request_repaint_after(std::time::Duration::from_millis(150));
            }),
            Upd::Error(e) => popup(ctx, "update", t("Mise à jour impossible", "Update failed"), |ui| {
                ui.label(e);
                ui.add_space(6.0);
                ui.vertical_centered(|ui| {
                    if ui.button("OK").clicked() {
                        next = Some(Upd::Idle);
                    }
                });
            }),
        }
        match next {
            Some(Upd::Downloading(r)) => self.download_update(r),
            Some(u) => self.upd = u,
            None => {}
        }
    }

    fn progress_popup(&mut self, ctx: &egui::Context) {
        let mut cancel: Option<&std::sync::atomic::AtomicBool> = None;
        let (title, frac, detail, stats): (&str, Option<f32>, String, String) = if self.scan_rx.is_some() {
            let p = &self.progress;
            let done = p.bytes.load(Relaxed);
            cancel = Some(&p.cancel);
            let (a, b, n, s) = (human(done), human(self.scan_total), p.files.load(Relaxed), self.scan_started.elapsed().as_secs_f32());
            (
                t("Analyse des disques", "Scanning drives"),
                Some((done as f32 / self.scan_total as f32).min(0.99)),
                p.current.lock().map(|c| c.clone()).unwrap_or_default(),
                tf!("{a} sur {b} — {n} candidats — {s:.0} s", "{a} of {b} — {n} candidates — {s:.0} s"),
            )
        } else if self.del_rx.is_some() {
            let p = &self.del_progress;
            cancel = Some(&p.cancel);
            let (done, total, freed) = (p.files.load(Relaxed) as usize, self.del_total.max(1), human(p.bytes.load(Relaxed)));
            (
                t("Envoi à la corbeille", "Moving to the Recycle Bin"),
                (done > 0).then(|| done as f32 / total as f32),
                p.current.lock().map(|c| c.clone()).unwrap_or_default(),
                tf!("{done} / {total} fichiers — {freed} libérés", "{done} / {total} files — {freed} freed"),
            )
        } else if self.llm_rx.is_some() {
            match &self.llm_phase {
                LlmPhase::Download => {
                    let got = std::fs::metadata(llm::download_target().1).map(|m| m.len()).unwrap_or(0);
                    let (a, b) = (human(got), human(llm::GGUF_SIZE));
                    (
                        t("Téléchargement du modèle IA", "Downloading the AI model"),
                        Some((got as f32 / llm::GGUF_SIZE as f32).min(1.0)),
                        "Qwen3 1.7B".into(),
                        tf!("{a} sur {b} (une seule fois)", "{a} of {b} (one time only)"),
                    )
                }
                LlmPhase::Analyze(i, n, dir) => {
                    cancel = Some(&self.llm_cancel);
                    (
                        t("Analyse IA des dossiers", "AI folder review"),
                        Some((*i - 1) as f32 / *n as f32),
                        dir.clone(),
                        tf!("Dossier {i} / {n}", "Folder {i} / {n}"),
                    )
                }
                _ => (
                    t("Chargement du modèle IA", "Loading the AI model"),
                    None,
                    "Qwen3 1.7B".into(),
                    t("Quelques secondes…", "A few seconds…").into(),
                ),
            }
        } else {
            return;
        };
        let mut stop = false;
        popup(ctx, "progress", title, |ui| {
            bar(ui, frac, 22.0, true);
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(detail).small().weak()).truncate());
            ui.label(stats);
            if cancel.is_some() {
                ui.add_space(6.0);
                ui.vertical_centered(|ui| {
                    stop = ui.button(format!("{} {}", ic::STOP, t("Arrêter", "Stop"))).clicked();
                });
            }
        });
        if stop {
            if let Some(c) = cancel {
                c.store(true, Relaxed);
            }
        }
    }
}

fn popup(ctx: &egui::Context, id: &str, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    let frame = egui::Frame::popup(&ctx.global_style()).shadow(egui::epaint::Shadow::NONE);
    egui::Modal::new(egui::Id::unique(id)).backdrop_color(Color32::TRANSPARENT).frame(frame).show(ctx, |ui| {
        ui.set_width(560.0);
        ui.vertical_centered(|ui| {
            ui.heading(title);
        });
        ui.add_space(8.0);
        body(ui);
    });
}

fn bar(ui: &mut egui::Ui, frac: Option<f32>, height: f32, label: bool) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, height), egui::Sense::hover());
    let r = height / 2.0;
    let p = ui.painter();
    p.rect_filled(rect, r, ui.visuals().extreme_bg_color);
    let fill = ui.visuals().selection.bg_fill;
    match frac {
        Some(f) => {
            let f = f.clamp(0.0, 1.0);
            if f > 0.0 {
                let fw = (rect.width() * f).max(2.0);
                p.rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(fw, height)), r.min(fw / 2.0), fill);
            }
            if label {
                p.text(rect.center(), egui::Align2::CENTER_CENTER, format!("{:.0} %", f * 100.0), egui::FontId::proportional(13.0), Color32::WHITE);
            }
        }
        None => {
            let t = ui.input(|i| i.time) as f32;
            let seg = rect.width() * 0.25;
            let x = (t * 0.6).fract() * (rect.width() + seg) - seg;
            let a = rect.left() + x.max(0.0);
            let b = (rect.left() + x + seg).min(rect.right());
            if b > a {
                p.rect_filled(egui::Rect::from_min_max(egui::pos2(a, rect.top()), egui::pos2(b, rect.bottom())), r, fill);
            }
            ui.ctx().request_repaint();
        }
    }
}

fn check(ui: &mut egui::Ui, on: &mut bool, label: &str) -> egui::Response {
    let icon = if *on { ic::CHECK_SQUARE } else { ic::SQUARE };
    let color = if *on { ui.visuals().selection.stroke.color } else { ui.visuals().text_color() };
    let text = if label.is_empty() { egui::RichText::new(icon).color(color) } else { egui::RichText::new(format!("{icon} {label}")).color(color) };
    let mut r = ui.add(egui::Button::new(text).frame(false));
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    r
}

fn current_last_used(path: &str) -> Option<i64> {
    std::fs::metadata(path).ok().map(|md| scan::last_used(&md))
}

fn open_in_explorer(path: &str) {
    let _ = std::process::Command::new("explorer").arg(format!("/select,{path}")).spawn();
}

fn relaunch_admin() {
    if let Ok(exe) = std::env::current_exe() {
        let cmd = format!("Start-Process -FilePath '{}' -Verb RunAs", exe.display().to_string().replace('\'', "''"));
        if std::process::Command::new("powershell").args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &cmd]).spawn().is_ok() {
            std::process::exit(0);
        }
    }
}

fn score_color(s: u8) -> Color32 {
    match s {
        80.. => GREEN,
        50.. => ORANGE,
        _ => RED,
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        self.poll();
        self.poll_update();
        let busy = self.scan_rx.is_some() || self.del_rx.is_some() || self.llm_rx.is_some();
        if busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }

        egui::Panel::top("top").show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.add_enabled(!busy, egui::Button::new(format!("{} {}", ic::ARROWS_CLOCKWISE, t("Rescanner", "Rescan")))).clicked() {
                    self.start_scan();
                }
                if ui
                    .button(format!("{} {}", ic::SHIELD_CHECK, t("Relancer en admin", "Restart as admin")))
                    .on_hover_text(t("Pour lire aussi les dossiers protégés", "To also read protected folders"))
                    .clicked()
                {
                    relaunch_admin();
                }
                ui.separator();
                ui.label(t("Inutilisé depuis plus de", "Unused for more than"));
                let r = ui.add(egui::Slider::new(&mut self.threshold, 30..=1825).suffix(t(" jours", " days")).logarithmic(true));
                if r.drag_stopped() || (r.changed() && !r.dragged()) {
                    self.dirty = true;
                }
                ui.separator();
                ui.label(t("Confiance min.", "Min. confidence"));
                if ui.add(egui::Slider::new(&mut self.min_score, 0..=100)).changed() {
                    self.dirty = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.menu_button(ic::GEAR, |ui| {
                        if check(ui, &mut self.auto_update, t("Mises à jour automatiques", "Automatic updates")).changed() {
                            update::set_auto(self.auto_update);
                        }
                        let can = self.upd_rx.is_none() && !busy;
                        if ui.add_enabled(can, egui::Button::new(format!("{} {}", ic::ARROWS_CLOCKWISE, t("Rechercher les mises à jour", "Check for updates")))).clicked() {
                            self.check_update(true);
                            ui.close();
                        }
                        ui.separator();
                        ui.label(RichText::new(format!("Canopy {}", update::VERSION)).weak());
                    });
                    let mut en = i18n::en();
                    ui.menu_button(format!("{} {} {}", ic::GLOBE, if en { "English" } else { "Français" }, ic::CARET_DOWN), |ui| {
                        if ui.selectable_value(&mut en, false, "Français").clicked() || ui.selectable_value(&mut en, true, "English").clicked() {
                            ui.close();
                        }
                    });
                    if en != i18n::en() {
                        i18n::set_en(en);
                        self.status.clear();
                        self.llm_status.clear();
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Files, format!("{} {}", ic::FILE, t("Fichiers", "Files")));
                ui.selectable_value(&mut self.tab, Tab::Folders, format!("{} {}", ic::FOLDER, t("Dossiers", "Folders")));
                ui.selectable_value(&mut self.tab, Tab::Ai, format!("{} {}", ic::BRAIN, t("IA locale", "Local AI")));
                ui.separator();
                ui.label(ic::MAGNIFYING_GLASS);
                if ui.text_edit_singleline(&mut self.search).changed() {
                    self.dirty = true;
                }
            });
        });

        egui::Panel::bottom("bottom").show(ui, |ui| {
            ui.horizontal(|ui| {
                let (n, s) = self.selection();
                let s = human(s);
                ui.label(RichText::new(tf!("Sélection : {n} fichiers — {s}", "Selection: {n} files — {s}")).strong());
                if ui.button(t("Tout ce qui est affiché", "Everything shown")).clicked() {
                    if let Some(d) = &mut self.data {
                        for &i in &d.rows {
                            d.sel[i] = true;
                        }
                    }
                }
                if ui
                    .button(t("Confiance ≥ 80", "Confidence ≥ 80"))
                    .on_hover_text(t("Sélectionne les fichiers jugés sans risque", "Selects the files rated safe"))
                    .clicked()
                {
                    self.select_where(|d, i| d.score(i) >= 80, true);
                }
                if ui.button(t("Rien", "None")).clicked() {
                    if let Some(d) = &mut self.data {
                        d.sel.iter_mut().for_each(|s| *s = false);
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn = egui::Button::new(
                        RichText::new(format!("{} {}", ic::TRASH, t("Envoyer à la corbeille", "Move to Recycle Bin"))).color(Color32::WHITE),
                    )
                    .fill(Color32::from_rgb(190, 60, 50));
                    if ui.add_enabled(n > 0 && !busy, btn).clicked() {
                        self.confirm = true;
                    }
                    let keep = egui::Button::new(format!("{} {}", ic::BOOKMARK_SIMPLE, t("Garder", "Keep")));
                    if ui
                        .add_enabled(n > 0 && !busy, keep)
                        .on_hover_text(t(
                            "Ne plus jamais proposer ces fichiers ; l'IA apprend à garder ce qui leur ressemble",
                            "Never suggest these files again; the AI learns to keep similar ones",
                        ))
                        .clicked()
                    {
                        self.keep_selected();
                    }
                });
            });
            if let Some(e) = &self.load_err {
                ui.colored_label(RED, e);
            }
            if !self.status.is_empty() {
                ui.label(&self.status);
            }
        });

        if self.confirm {
            let (n, s) = self.selection();
            let s = human(s);
            let (mut yes, mut no) = (false, false);
            popup(ctx, "confirm", t("Confirmer", "Confirm"), |ui| {
                ui.label(tf!("Envoyer {n} fichiers ({s}) à la corbeille ?", "Move {n} files ({s}) to the Recycle Bin?"));
                ui.label(RichText::new(t(
                    "Un fichier utilisé depuis le scan sera ignoré.",
                    "Any file used since the scan is skipped.",
                )).small().weak());
                ui.add_space(6.0);
                ui.vertical_centered(|ui| {
                    ui.horizontal(|ui| {
                        yes = ui.button(format!("{} {}", ic::TRASH, t("Oui, supprimer", "Yes, delete"))).clicked();
                        no = ui.button(format!("{} {}", ic::X, t("Annuler", "Cancel"))).clicked();
                    });
                });
            });
            if yes {
                self.confirm = false;
                self.delete_selected();
            } else if no {
                self.confirm = false;
            }
        }

        self.progress_popup(ctx);
        if !busy {
            self.update_popup(ctx);
        }
        if self.upd_rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }

        egui::Panel::left("cats").resizable(false).exact_size(270.0).show(ui, |ui| {
            let Some(d) = &self.data else { return };
            ui.heading(t("Récupérable", "Reclaimable"));
            let total: u64 = d.cat_sizes.values().map(|x| x.0).sum();
            ui.label(RichText::new(human(total)).size(26.0).strong().color(GREEN));
            ui.add_space(6.0);
            if ui.selectable_label(self.cat_filter.is_none(), t("Tout", "All")).clicked() {
                self.cat_filter = None;
                self.dirty = true;
            }
            for c in Cat::ALL {
                let (s, n) = d.cat_sizes.get(&c).copied().unwrap_or_default();
                let r = ui.selectable_label(self.cat_filter == Some(c), format!("{}  —  {}  ({n})", c.label(), human(s)));
                bar(ui, Some(if total > 0 { s as f32 / total as f32 } else { 0.0 }), 4.0, false);
                if r.clicked() {
                    self.cat_filter = Some(c);
                    self.dirty = true;
                }
            }
            ui.add_space(10.0);
            ui.separator();
            ui.label(
                RichText::new(t(
                    "Proposé seulement si inutilisé et sans activité récente dans son dossier : temporaires et journaux après 2 j, caches après 7 j, installeurs et artefacts de build après 30 j, dossier (ou projet entier) inactif aussi longtemps, autres fichiers de 1 Mo et plus. Jamais proposés : corbeille, Windows, Program Files, ProgramData, navigateurs, données et caches des applis (Discord, Spotify…), .exe/.dll, OneDrive, fichiers système cachés. Jeux exclus du scan.",
                    "Suggested only when unused and nothing nearby was used recently: temporary files and logs after 2 days, caches after 7 days, installers and build artifacts after 30 days, with the folder (or whole project) idle as long, other files from 1 MB. Never suggested: Recycle Bin, Windows, Program Files, ProgramData, browsers, app data and caches (Discord, Spotify…), .exe/.dll, OneDrive, hidden system files. Games are excluded from the scan.",
                ))
                .small()
                .weak(),
            );
        });

        egui::CentralPanel::default().show(ui, |ui| match self.tab {
            Tab::Files => self.files_tab(ui),
            Tab::Folders => self.dirs_tab(ui),
            Tab::Ai => self.ai_tab(ui),
        });
    }
}

impl App {
    fn files_tab(&mut self, ui: &mut egui::Ui) {
        let Some(d) = &mut self.data else { return };
        let n = d.rows.len();
        ui.label(tf!(
            "{n} fichiers affichés (triés par taille). Double-clic sur un chemin : ouvrir dans l'Explorateur.",
            "{n} files shown (sorted by size). Double-click a path to open it in Explorer."
        ));
        TableBuilder::new(ui)
            .striped(true)
            .column(Column::exact(24.0))
            .column(Column::exact(80.0))
            .column(Column::exact(90.0))
            .column(Column::exact(170.0))
            .column(Column::exact(80.0))
            .column(Column::remainder().clip(true))
            .header(20.0, |mut h| {
                for c in [
                    "",
                    t("Taille", "Size"),
                    t("Inutilisé", "Unused"),
                    t("Catégorie", "Category"),
                    t("Confiance", "Confidence"),
                    t("Chemin", "Path"),
                ] {
                    h.col(|ui| {
                        ui.strong(c);
                    });
                }
            })
            .body(|body| {
                body.rows(20.0, d.rows.len(), |mut row| {
                    let i = d.rows[row.index()];
                    let age = d.age(i);
                    let sc = d.score(i);
                    let f = &d.files[i];
                    row.col(|ui| {
                        check(ui, &mut d.sel[i], "");
                    });
                    row.col(|ui| {
                        ui.label(human(f.size));
                    });
                    row.col(|ui| {
                        ui.label(format!("{age}{}", t(" j", " d")));
                    });
                    row.col(|ui| {
                        ui.label(f.cat.label());
                    });
                    row.col(|ui| {
                        ui.colored_label(score_color(sc), format!("{sc}%"));
                    });
                    row.col(|ui| {
                        if ui.add(egui::Label::new(&*f.path).truncate().sense(egui::Sense::click())).double_clicked() {
                            open_in_explorer(&f.path);
                        }
                    });
                });
            });
    }

    fn dirs_tab(&mut self, ui: &mut egui::Ui) {
        if self.data.is_none() {
            return;
        }
        ui.horizontal(|ui| {
            if ui.button(format!("{} {}", ic::ARROW_UP, t("Racine", "Root"))).clicked() {
                self.cur_dir = None;
            }
            if let Some(c) = self.cur_dir.clone() {
                if ui.button(format!("{} {}", ic::ARROW_LEFT, t("Parent", "Parent"))).clicked() {
                    self.cur_dir = parent_dir(&c).map(Into::into);
                }
                ui.strong(&*c);
                if ui.button(t("Sélectionner tout le récupérable ici", "Select everything reclaimable here")).clicked() {
                    self.select_where(|d, i| d.files[i].path.starts_with(&*c), true);
                }
                if ui.button(format!("{} {}", ic::FOLDER_OPEN, t("Ouvrir", "Open"))).clicked() {
                    let _ = std::process::Command::new("explorer").arg(&*c).spawn();
                }
            }
        });
        let Some(d) = &self.data else { return };
        let mut list: Vec<Box<str>> = match &self.cur_dir {
            None => d.roots.clone(),
            Some(c) => d.children.get(c).cloned().unwrap_or_default(),
        };
        list.sort_unstable_by_key(|x| std::cmp::Reverse(d.dir_total.get(x).copied().unwrap_or(0)));
        let parent_total = match &self.cur_dir {
            None => list.iter().filter_map(|x| d.dir_total.get(x)).sum::<u64>(),
            Some(c) => d.dir_total.get(c).copied().unwrap_or(0),
        }
        .max(1);
        let mut go = None;
        TableBuilder::new(ui)
            .striped(true)
            .column(Column::exact(90.0))
            .column(Column::exact(160.0))
            .column(Column::exact(100.0))
            .column(Column::remainder().clip(true))
            .header(20.0, |mut h| {
                for c in [t("Taille", "Size"), "", t("Récupérable", "Reclaimable"), t("Dossier", "Folder")] {
                    h.col(|ui| {
                        ui.strong(c);
                    });
                }
            })
            .body(|body| {
                body.rows(20.0, list.len(), |mut row| {
                    let k = &list[row.index()];
                    let size = d.dir_total.get(k).copied().unwrap_or(0);
                    let r = d.reclaim.get(k).copied().unwrap_or(0);
                    row.col(|ui| {
                        ui.label(human(size));
                    });
                    row.col(|ui| {
                        bar(ui, Some(size as f32 / parent_total as f32), 12.0, false);
                    });
                    row.col(|ui| {
                        if r > 0 {
                            ui.colored_label(GREEN, human(r));
                        }
                    });
                    row.col(|ui| {
                        let name = parent_dir(k).map_or(&**k, |p| &k[p.len()..]);
                        if ui.add(egui::Label::new(name).sense(egui::Sense::click())).clicked() {
                            go = Some(k.clone());
                        }
                    });
                });
            });
        if go.is_some() {
            self.cur_dir = go;
        }
    }

    fn ai_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("{} {}", ic::BRAIN, t("LLM local : Qwen3 1.7B", "Local LLM: Qwen3 1.7B")));
        ui.label(tf!(
            "Un modèle de langage tourne sur ton processeur, hors ligne. Il examine les {LLM_FOLDERS} plus gros dossiers candidats \
et donne un verdict argumenté (≈ 2,5 s par dossier). Les verdicts sont mémorisés : un dossier déjà jugé ne coûte plus rien. \
Par sécurité, il ne peut confirmer « supprimer » que pour des déchets reconnus (caches, temporaires, journaux…).",
            "A language model runs on your processor, offline. It reviews the {LLM_FOLDERS} largest candidate folders \
and gives a reasoned verdict (≈ 2.5 s per folder). Verdicts are saved: a folder already reviewed costs nothing. \
For safety, it can only confirm \"delete\" for recognised junk (caches, temporary files, logs…)."
        ));
        if llm::find_model().is_none() && self.llm_rx.is_none() {
            ui.label(
                RichText::new(t(
                    "Modèle absent : il sera téléchargé (1,1 Go) au premier lancement.",
                    "Model missing: it will be downloaded (1.1 GB) on first run.",
                ))
                .weak(),
            );
        }
        ui.horizontal(|ui| {
            let running = self.llm_rx.is_some();
            let analyse = egui::Button::new(format!("{} {}", ic::SPARKLE, t("Analyser les dossiers", "Review folders")));
            if ui.add_enabled(!running && self.data.is_some(), analyse).clicked() {
                self.start_llm();
            }
            if !running
                && !self.model.verdicts.is_empty()
                && ui
                    .button(format!("{} {}", ic::ERASER, t("Oublier les verdicts", "Forget verdicts")))
                    .on_hover_text(t("Réanalyser tous les dossiers au prochain lancement", "Review every folder again next time"))
                    .clicked()
            {
                self.model.verdicts.clear();
                self.llm_out.clear();
                let _ = self.model.save();
            }
        });
        if !self.llm_status.is_empty() {
            ui.label(&self.llm_status);
        }
        if !self.llm_out.is_empty() {
            if ui.button(format!("{} {}", ic::CHECKS, t("Sélectionner tous les dossiers « supprimer »", "Select every \"delete\" folder"))).clicked() {
                let dirs: std::collections::HashSet<String> =
                    self.llm_out.iter().filter(|x| x.1 == "delete").map(|x| x.0.clone()).collect();
                self.select_where(
                    |d, i| d.files[i].cat.is_junk() && d.score(i) >= 50 && parent_dir(&d.files[i].path).is_some_and(|p| dirs.contains(p)),
                    true,
                );
            }
            let mut pick = None;
            egui::ScrollArea::vertical().id_salt("llm").max_height(320.0).show(ui, |ui| {
                for (p, v, r) in &self.llm_out {
                    let c = match v.as_str() {
                        "delete" => GREEN,
                        "keep" => RED,
                        _ => ORANGE,
                    };
                    ui.horizontal(|ui| {
                        ui.add_sized([70.0, 18.0], egui::Label::new(RichText::new(verdict_label(v)).color(c).strong()));
                        if v == "delete" && ui.small_button(t("Sélectionner", "Select")).clicked() {
                            pick = Some(p.clone());
                        }
                        ui.add(egui::Label::new(p.as_str()).truncate()).on_hover_text(p.as_str());
                    });
                    ui.horizontal(|ui| {
                        ui.add_space(78.0);
                        ui.label(RichText::new(r).weak());
                    });
                    ui.add_space(4.0);
                }
            });
            if let Some(p) = pick {
                self.select_where(|d, i| d.files[i].cat.is_junk() && parent_dir(&d.files[i].path) == Some(p.as_str()), true);
            }
        }
        ui.add_space(12.0);
        ui.separator();
        ui.heading(format!("{} {}", ic::GRAPH, t("Modèle qui apprend de tes choix", "Model that learns from your choices")));
        ui.label(t(
            "Un modèle de machine learning (régression logistique) tourne sur ton PC, hors ligne. \
Il part des règles de Canopy puis apprend de tes choix : chaque fichier envoyé à la corbeille lui apprend « supprimable », \
chaque fichier marqué « Garder » lui apprend « à conserver ». Il en déduit la confiance des fichiers qui se ressemblent \
(même dossier, même extension).",
            "A machine learning model (logistic regression) runs on your PC, offline. \
It starts from Canopy's rules and learns from your choices: every file moved to the Recycle Bin teaches it \"deletable\", \
every file marked \"Keep\" teaches it \"keep\". It uses that to rate similar files \
(same folder, same extension).",
        ));
        ui.add_space(6.0);
        let n = self.model.examples;
        ui.label(RichText::new(tf!("{n} exemples appris", "{n} examples learned")).strong());
        let top = self.model.top_features(25);
        if top.is_empty() {
            ui.label(
                RichText::new(t(
                    "Rien d'appris pour l'instant : supprime ou garde des fichiers pour l'entraîner.",
                    "Nothing learned yet: delete or keep files to train it.",
                ))
                .weak(),
            );
        } else {
            ui.label(t("Ce qui influence le plus ses décisions :", "What influences its decisions most:"));
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                egui::Grid::new("feat").striped(true).num_columns(2).show(ui, |ui| {
                    for (name, w) in &top {
                        let (txt, c) = if *w > 0.0 {
                            (format!("{} {}", ic::ARROW_UP, t("pousse à supprimer", "leans to delete")), GREEN)
                        } else {
                            (format!("{} {}", ic::ARROW_DOWN, t("pousse à garder", "leans to keep")), RED)
                        };
                        ui.colored_label(c, format!("{txt} ({w:+.2})"));
                        ui.label(name);
                        ui.end_row();
                    }
                });
            });
        }
        ui.add_space(10.0);
        if ui
            .button(format!("{} {}", ic::ARROW_COUNTER_CLOCKWISE, t("Réinitialiser l'IA", "Reset the AI")))
            .on_hover_text(t("Oublie tout l'apprentissage et la liste des fichiers gardés", "Forgets everything learned and the kept-files list"))
            .clicked()
        {
            if let Some(d) = &mut self.data {
                for i in 0..d.files.len() {
                    if self.model.kept.contains(&*d.files[i].path) {
                        d.deleted[i] = false;
                    }
                }
            }
            self.model = Model::default();
            if let Err(e) = self.model.save() {
                self.status = tf!("IA : impossible d'enregistrer ({e}).", "AI: could not save ({e}).");
            }
            if let Some(d) = &mut self.data {
                d.rescore(&self.model);
            }
            self.dirty = true;
        }
    }
}

fn main() -> eframe::Result {
    i18n::init();
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_title("Canopy")
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).expect("icon.png")),
        ..Default::default()
    };
    eframe::run_native(
        "Canopy",
        opts,
        Box::new(|cc| {
            let mut fonts = egui::FontDefinitions::default();
            egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
            cc.egui_ctx.set_fonts(fonts);
            Ok(Box::new(App::new()))
        }),
    )
}
