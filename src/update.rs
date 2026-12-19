use sha2::{Digest, Sha256};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

const REPO: &str = "ilyopp/canopy";
const NO_WINDOW: u32 = 0x0800_0000;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
    url: String,
    pub size: u64,
    sha256: Option<String>,
}

fn settings() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("Canopy").join("updates.txt")
}

pub fn auto() -> bool {
    std::fs::read_to_string(settings()).map_or(true, |s| s.trim() != "manual")
}

pub fn set_auto(on: bool) {
    let p = settings();
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let _ = std::fs::write(p, if on { "auto" } else { "manual" });
}

pub fn curl() -> Command {
    let mut c = Command::new("curl.exe");
    c.creation_flags(NO_WINDOW);
    c
}

fn parts(v: &str) -> Vec<u64> {
    v.trim_start_matches('v').split('.').map(|x| x.parse().unwrap_or(0)).collect()
}

pub fn newer(remote: &str, local: &str) -> bool {
    parts(remote) > parts(local)
}

pub fn latest() -> Result<Release, String> {
    let out = curl()
        .args(["-sSfL", "--max-time", "20", "-H", "Accept: application/vnd.github+json", "-H", "User-Agent: Canopy"])
        .arg(format!("https://api.github.com/repos/{REPO}/releases/latest"))
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let asset = v["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"].as_str().is_some_and(|n| n.starts_with("Canopy-Setup") && n.ends_with(".exe"))))
        .ok_or("no setup in the latest release")?;
    Ok(Release {
        version: v["tag_name"].as_str().unwrap_or("").chars().filter(|c| c.is_ascii_digit() || *c == '.').collect(),
        notes: v["body"].as_str().unwrap_or("").to_string(),
        url: asset["browser_download_url"].as_str().unwrap_or("").to_string(),
        size: asset["size"].as_u64().unwrap_or(0),
        sha256: asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_lowercase),
    })
}

pub fn part_path(r: &Release) -> PathBuf {
    std::env::temp_dir().join(format!("Canopy-Setup-{}.exe.part", r.version))
}

pub fn download(r: &Release) -> Result<PathBuf, String> {
    let part = part_path(r);
    if r.sha256.is_none() || r.version.is_empty() {
        return Err("the release has no SHA-256 digest".into());
    }
    let st = curl()
        .args(["-sSfL", "--retry", "3", "--connect-timeout", "20", "--speed-limit", "1024", "--speed-time", "60", "-o"]).arg(&part).arg(&r.url).status().map_err(|e| e.to_string())?;
    if !st.success() {
        return Err(format!("download failed ({})", r.url));
    }
    let data = std::fs::read(&part).map_err(|e| e.to_string())?;
    let bad = (r.size > 0 && data.len() as u64 != r.size)
        || r.sha256.as_ref().is_none_or(|h| *h != Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect::<String>());
    if bad {
        let _ = std::fs::remove_file(&part);
        return Err("the downloaded setup is corrupted".into());
    }
    let exe = part.with_extension("");
    std::fs::rename(&part, &exe).map_err(|e| e.to_string())?;
    Ok(exe)
}

pub fn install(setup: &PathBuf, english: bool) -> Result<(), String> {
    let mut child = Command::new(setup)
        .args(["/SILENT", "/SP-", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS"])
        .arg(if english { "/LANG=en" } else { "/LANG=fr" })
        .spawn()
        .map_err(|e| e.to_string())?;
    std::thread::sleep(std::time::Duration::from_millis(1500));
    match child.try_wait() {
        Ok(Some(st)) if !st.success() => Err(format!("the setup stopped ({st})")),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions() {
        assert!(super::newer("1.1.0", "1.0.0"));
        assert!(super::newer("v1.10.0", "1.9.3"));
        assert!(!super::newer("1.0.0", "1.0.0"));
        assert!(!super::newer("0.9", "1.0.0"));
    }

    #[test]
    #[ignore]
    fn latest() {
        let r = super::latest().unwrap();
        println!("{} {} {:?}", r.version, r.size, r.sha256);
        assert!(!r.version.is_empty() && r.size > 0);
        let p = super::download(&r).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().len(), r.size);
        std::fs::remove_file(p).unwrap();
    }
}
