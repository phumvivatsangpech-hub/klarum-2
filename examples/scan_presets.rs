//! Developer helper: prints the settings of every preset file in a folder (one JSON per line),
//! leaving out note clips and embedded sample data.
use serde_json::Value;
fn strip(v: &mut Value) {
    if let Value::Object(m) = v {
        for k in ["clip", "embeddedWTData", "lfo", "curveVals"] { m.remove(k); }
        for (_, x) in m.iter_mut() { strip(x); }
    } else if let Value::Array(a) = v {
        if a.len() > 64 { a.truncate(4); }
        for x in a { strip(x); }
    }
}
fn walk(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(d).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() { walk(&p, out) } else if p.extension().map(|x| x == "SerumPreset").unwrap_or(false) { out.push(p) }
    }
}
fn main() {
    let root = std::env::args().nth(1).expect("folder");
    let mut files = vec![];
    walk(std::path::Path::new(&root), &mut files);
    for f in files {
        match wavecraft::import::read_raw(&f) {
            Ok(mut r) => { strip(&mut r.data); println!("{}", serde_json::json!({"file": f.to_string_lossy(), "data": r.data})); }
            Err(e) => eprintln!("{}: {}", f.display(), e),
        }
    }
}
