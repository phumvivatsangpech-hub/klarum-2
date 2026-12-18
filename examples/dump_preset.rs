fn main() {
    let p = std::env::args().nth(1).expect("path");
    let r = wavecraft::import::read_raw(std::path::Path::new(&p)).unwrap();
    println!("{}", serde_json::to_string_pretty(&r.data).unwrap());
}
