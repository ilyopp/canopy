
use crate::classify::{score, Cat};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const LR: f32 = 0.3;
const EPOCHS: usize = 4;
const CLIP: f32 = 6.0;

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Model {
    dir: HashMap<String, f32>,
    ext: HashMap<String, f32>,
    pub examples: u64,
    pub kept: HashSet<String>,
    pub verdicts: HashMap<String, (String, String)>,
}

pub struct Sample<'a> {
    pub path: &'a str,
    pub cat: Cat,
    pub age_days: i64,
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

fn prior_logit(s: &Sample) -> f32 {
    let p = (score(s.cat, s.age_days) as f32 / 100.0).clamp(0.02, 0.98);
    (p / (1.0 - p)).ln()
}

fn dir_tokens(path: &str) -> impl Iterator<Item = String> + '_ {
    let parent = path.rsplit_once('\\').map_or("", |(d, _)| d);
    parent.split('\\').skip(1).filter(|t| !t.is_empty()).map(str::to_lowercase)
}

fn ext_of(path: &str) -> String {
    let name = path.rsplit('\\').next().unwrap_or(path);
    name.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_lowercase())
}

impl Model {
    fn path() -> std::path::PathBuf {
        let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
        std::path::Path::new(&base).join("Canopy").join("model.json")
    }

    pub fn load() -> Result<Self, String> {
        let p = Self::path();
        let Ok(b) = std::fs::read(&p) else { return Ok(Self::default()) };
        serde_json::from_slice(&b).map_err(|e| {
            let _ = std::fs::rename(&p, p.with_extension("json.bak"));
            crate::tf!("model.json illisible ({e}), mis de côté en model.json.bak : l'IA repart de zéro.", "model.json unreadable ({e}), moved to model.json.bak: the AI starts over.")
        })
    }

    pub fn save(&self) -> std::io::Result<()> {
        let p = Self::path();
        std::fs::create_dir_all(p.parent().unwrap())?;
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(self)?)?;
        std::fs::rename(tmp, p)
    }

    fn logit(&self, s: &Sample) -> f32 {
        let g = |m: &HashMap<String, f32>, k: &str| m.get(k).copied().unwrap_or(0.0);
        let mut z = prior_logit(s);
        z += dir_tokens(s.path).map(|t| g(&self.dir, &t)).sum::<f32>();
        z += g(&self.ext, &ext_of(s.path));
        z
    }

    pub fn predict(&self, s: &Sample) -> u8 {
        (sigmoid(self.logit(s)) * 100.0).round() as u8
    }

    pub fn train(&mut self, batch: &[(Sample, bool)]) {
        for _ in 0..EPOCHS {
            for (s, y) in batch {
                let err = sigmoid(self.logit(s)) - if *y { 1.0 } else { 0.0 };
                let step = |w: &mut f32| *w = (*w - LR * err).clamp(-CLIP, CLIP);
                let toks: Vec<String> = dir_tokens(s.path).collect();
                let share = LR * err / toks.len().max(1) as f32;
                for t in toks {
                    let w = self.dir.entry(t).or_default();
                    *w = (*w - share).clamp(-CLIP, CLIP);
                }
                step(self.ext.entry(ext_of(s.path)).or_default());
            }
        }
    }

    pub fn top_features(&self, n: usize) -> Vec<(String, f32)> {
        let mut v: Vec<(String, f32)> = self.dir.iter().map(|(k, w)| (crate::tf!("dossier « {k} »", "folder \"{k}\""), *w))
            .chain(self.ext.iter().map(|(k, w)| (crate::tf!("extension .{k}", "extension .{k}"), *w)))
            .filter(|x| x.1.abs() > 0.05)
            .collect();
        v.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
        v.truncate(n);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn learns() {
        let mut m = Model::default();
        let s = |p| Sample { path: p, cat: Cat::Old, age_days: 400, };
        let a = s("c:\\users\\a\\projets\\vieux\\x.bin");
        let base = m.predict(&a);
        assert_eq!(base, score(Cat::Old, 400));
        m.train(&[(s("c:\\users\\a\\projets\\vieux\\y.bin"), true), (s("c:\\users\\a\\projets\\vieux\\z.bin"), true)]);
        assert!(m.predict(&a) > base, "doit généraliser aux voisins supprimés");
        for _ in 0..5 {
            m.train(&[(s("c:\\users\\a\\projets\\vieux\\w.bin"), false)]);
        }
        assert!(m.predict(&a) < 90);
        let txt = serde_json::to_string(&m).unwrap();
        let m2: Model = serde_json::from_str(&txt).unwrap();
        assert_eq!(m2.predict(&a), m.predict(&a));
    }
}
