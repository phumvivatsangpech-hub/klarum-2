//! Preset packs: installing, listing, removing and making them.
//!
//! A pack is unpacked into `<data>/Packs/<pack name>/`. It may hold presets of the original
//! synth (".SerumPreset", converted when picked, with the pack's "Tables" folder for their
//! wavetables) and Klarum presets (".json") with their wavetables (".wav", copied into the
//! wavetable folder so the presets find them).
//!
//! Accepted: a folder, a ".zip", a ".SerumPack" (the original synth's pack: a zip archive with
//! a ".SerumPack.json" description) or a ".klarumpack" (a zip made by `make_pack`).
use crate::convert;
use crate::patch::Patch;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Category prefix of presets from installed packs (like `convert::IMPORTED`).
pub const PACKS: &str = "Packs";
pub const KLARUM_EXT: &str = "klarumpack";

pub fn dir(root: &Path) -> PathBuf {
    root.join("Packs")
}

pub struct Installed {
    pub name: String,
    pub serum_presets: usize,
    pub klarum_presets: usize,
    pub tables: usize,
}

pub struct PackInfo {
    pub name: String,
    pub path: PathBuf,
    pub presets: usize,
}

fn is_ext(p: &Path, ext: &str) -> bool {
    p.extension().map(|x| x.eq_ignore_ascii_case(ext)).unwrap_or(false)
}

/// Is this a file the pack installer takes?
pub fn is_pack_file(p: &Path) -> bool {
    ["zip", "serumpack", KLARUM_EXT, "fxp"].iter().any(|e| is_ext(p, e))
}

fn files_under(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 10 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.filter_map(|e| e.ok()) {
        let p = e.path();
        if p.is_dir() {
            files_under(&p, depth + 1, out);
        } else {
            out.push(p);
        }
    }
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for e in std::fs::read_dir(from).map_err(|e| e.to_string())?.filter_map(|e| e.ok()) {
        let p = e.path();
        let t = to.join(e.file_name());
        if p.is_dir() {
            copy_dir(&p, &t)?;
        } else {
            std::fs::copy(&p, &t).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// A pack name read from a ".SerumPack.json" or "klarum-pack.json" description, if any.
fn name_from_manifest(text: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    for k in ["name", "packName", "pack_name", "title", "Name", "PackName"] {
        if let Some(s) = v.get(k).and_then(|x| x.as_str()) {
            if !s.trim().is_empty() {
                return Some(s.trim().to_string());
            }
        }
    }
    None
}

fn unzip(src: &Path, dest: &Path) -> Result<Option<String>, String> {
    let f = std::fs::File::open(src).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|_| {
        "this file is not a pack the app can open (it should be a zip archive inside)".to_string()
    })?;
    let mut manifest = None;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(|e| e.to_string())?;
        // enclosed_name refuses paths that would land outside the pack folder
        let Some(rel) = file.enclosed_name() else { continue };
        let out = dest.join(&rel);
        if file.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        let fname = rel.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        if fname.ends_with(".serumpack.json") || fname == "klarum-pack.json" {
            manifest = name_from_manifest(&String::from_utf8_lossy(&bytes)).or(manifest);
        }
        std::fs::write(&out, bytes).map_err(|e| e.to_string())?;
    }
    Ok(manifest)
}

/// Install a pack from a file or folder. Wavetables of Klarum presets go into `table_dir`.
pub fn install(root: &Path, src: &Path, table_dir: Option<&Path>) -> Result<Installed, String> {
    if is_ext(src, "fxp") {
        return Err(
            "Presets of the first version of the original synth (.fxp) can't be read yet. Send one of these files so support can be added."
                .into(),
        );
    }
    let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Pack".into());
    let stem = stem.trim_end_matches(".SerumPack").to_string();
    let packs = dir(root);
    std::fs::create_dir_all(&packs).map_err(|e| e.to_string())?;
    let tmp = packs.join(format!(".installing-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let res = (|| -> Result<Installed, String> {
        let manifest = if src.is_dir() {
            copy_dir(src, &tmp)?;
            None
        } else {
            unzip(src, &tmp)?
        };
        // a zip holding one top folder: use that folder as the pack
        let mut content = tmp.clone();
        let entries: Vec<PathBuf> = std::fs::read_dir(&tmp).map_err(|e| e.to_string())?.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        let mut top_name = None;
        if entries.len() == 1 && entries[0].is_dir() {
            content = entries[0].clone();
            top_name = content.file_name().map(|n| n.to_string_lossy().to_string());
        }
        let name = crate::record::safe_file_name(&manifest.or(top_name).unwrap_or(stem.clone()));
        let mut files = vec![];
        files_under(&content, 0, &mut files);
        let serum = files.iter().filter(|p| is_ext(p, "SerumPreset")).count();
        let klarum: Vec<&PathBuf> = files
            .iter()
            .filter(|p| is_ext(p, "json") && !p.to_string_lossy().to_lowercase().ends_with(".serumpack.json"))
            .filter(|p| std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str::<Patch>(&t).ok()).is_some())
            .collect();
        if serum == 0 && klarum.is_empty() {
            return Err("No presets were found in this pack.".into());
        }
        // Klarum wavetables: next to its presets, in a "Wavetables" folder
        let mut tables = 0;
        if let Some(td) = table_dir {
            let _ = std::fs::create_dir_all(td);
            for p in files.iter().filter(|p| is_ext(p, "wav")) {
                let in_wt = p.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().eq_ignore_ascii_case("Wavetables")).unwrap_or(false);
                if in_wt {
                    let to = td.join(p.file_name().unwrap());
                    if !to.exists() && std::fs::copy(p, &to).is_ok() {
                        tables += 1;
                    }
                }
            }
        }
        let target = crate::record::unique_path(&packs, &name, "");
        std::fs::rename(&content, &target).or_else(|_| copy_dir(&content, &target)).map_err(|e| e.to_string())?;
        let final_name = target.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(name);
        Ok(Installed { name: final_name, serum_presets: serum, klarum_presets: klarum.len(), tables })
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    res
}

pub fn list(root: &Path) -> Vec<PackInfo> {
    let mut v = vec![];
    if let Ok(rd) = std::fs::read_dir(dir(root)) {
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if !p.is_dir() || name.starts_with('.') {
                continue;
            }
            let mut files = vec![];
            files_under(&p, 0, &mut files);
            let presets = files.iter().filter(|f| is_ext(f, "SerumPreset") || is_ext(f, "json")).count();
            v.push(PackInfo { name, path: p, presets });
        }
    }
    v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    v
}

pub fn remove(root: &Path, name: &str) -> Result<(), String> {
    let p = dir(root).join(name);
    if p.parent() != Some(dir(root).as_path()) || name.contains("..") || name.is_empty() {
        return Err("not a pack".into());
    }
    std::fs::remove_dir_all(p).map_err(|e| e.to_string())
}

/// Every preset of the installed packs: original-synth presets to convert when picked
/// (category "Packs/<pack>/<folder>"), and Klarum presets ready to use.
pub fn scan(root: &Path) -> (Vec<convert::Entry>, Vec<Patch>) {
    let mut entries = vec![];
    let mut patches = vec![];
    for pack in list(root) {
        for mut e in convert::scan(&pack.path) {
            let rest = e.category.strip_prefix(convert::IMPORTED).unwrap_or("").trim_start_matches('/').to_string();
            e.category = if rest.is_empty() { format!("{PACKS}/{}", pack.name) } else { format!("{PACKS}/{}/{rest}", pack.name) };
            entries.push(e);
        }
        let mut files = vec![];
        files_under(&pack.path, 0, &mut files);
        files.sort();
        for f in files.iter().filter(|f| is_ext(f, "json")) {
            if let Some(mut p) = std::fs::read_to_string(f).ok().and_then(|t| serde_json::from_str::<Patch>(&t).ok()) {
                p.category = format!("{PACKS}/{}", pack.name);
                p.sanitize();
                patches.push(p);
            }
        }
    }
    (entries, patches)
}

/// Make a Klarum pack (zip) of presets and the user wavetables they use.
pub fn make_pack(out: &Path, name: &str, presets: &[Patch], table_dir: Option<&Path>) -> Result<usize, String> {
    let f = std::fs::File::create(out).map_err(|e| e.to_string())?;
    let mut z = zip::ZipWriter::new(f);
    let opt = zip::write::SimpleFileOptions::default();
    let w = |e: zip::result::ZipError| e.to_string();
    z.start_file("klarum-pack.json", opt).map_err(w)?;
    z.write_all(serde_json::json!({ "name": name, "presets": presets.len() }).to_string().as_bytes()).map_err(|e| e.to_string())?;
    let mut used = std::collections::BTreeSet::new();
    let mut names = std::collections::HashSet::new();
    for p in presets {
        let mut fname = crate::record::safe_file_name(&p.name);
        let mut k = 2;
        while !names.insert(fname.clone()) {
            fname = format!("{} ({k})", crate::record::safe_file_name(&p.name));
            k += 1;
        }
        z.start_file(format!("{name}/Presets/{fname}.json"), opt).map_err(w)?;
        z.write_all(serde_json::to_string_pretty(p).map_err(|e| e.to_string())?.as_bytes()).map_err(|e| e.to_string())?;
        for o in &p.osc {
            if let Some(stem) = o.table.strip_prefix("User/") {
                used.insert(stem.to_string());
            }
        }
    }
    if let Some(td) = table_dir {
        for stem in used {
            let src = td.join(format!("{stem}.wav"));
            if let Ok(bytes) = std::fs::read(&src) {
                z.start_file(format!("{name}/Wavetables/{stem}.wav"), opt).map_err(w)?;
                z.write_all(&bytes).map_err(|e| e.to_string())?;
            }
        }
    }
    z.finish().map_err(w)?;
    Ok(presets.len())
}
