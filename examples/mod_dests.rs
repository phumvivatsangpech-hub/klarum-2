//! Dev helper: count modulation destinations used in a preset library.
use std::collections::BTreeMap;
fn main() {
    let lib = std::env::args().nth(1).unwrap_or("D:/plugin/Serum 2 Presets".into());
    let mut c: BTreeMap<String, usize> = BTreeMap::new();
    for e in wavecraft::convert::scan(std::path::Path::new(&lib)) {
        let Ok(r) = wavecraft::import::read_raw(&e.path) else { continue };
        for s in 0..64 {
            let Some(m) = r.data.get(format!("ModSlot{s}")) else { continue };
            let ty = m.get("destModuleTypeString").and_then(|v| v.as_str()).unwrap_or("-");
            let pn = m.get("destModuleParamName").and_then(|v| v.as_str()).unwrap_or("-");
            let src = m.get("source").and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|v| v.as_i64()).unwrap_or(-1);
            *c.entry(format!("{ty} {pn}")).or_default() += 1;
            *c.entry(format!("  src {src}")).or_default() += 1;
        }
    }
    let mut v: Vec<_> = c.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    for (k, n) in v.iter().take(70) {
        println!("{n:6} {k}");
    }
}
