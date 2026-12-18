//! WaveCraft: a wavetable synthesizer for desktop and Android.
pub mod audio;
pub mod audiofile;
pub mod capture;
pub mod chord;
pub mod convert;
pub mod dsp;
pub mod export;
pub mod import;
pub mod midi;
pub mod packs;
pub mod patch;
pub mod presets;
pub mod progression;
pub mod project;
pub mod record;
pub mod theory;
pub mod transport;
pub mod ui;

#[cfg(target_os = "android")]
pub mod android;

/// The app icon, built into the program.
#[cfg(not(target_os = "android"))]
fn window_icon() -> Option<eframe::egui::IconData> {
    let dec = png::Decoder::new(std::io::Cursor::new(&include_bytes!("../assets/icon.png")[..]));
    let mut r = dec.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    buf.truncate(info.buffer_size());
    Some(eframe::egui::IconData { rgba: buf, width: info.width, height: info.height })
}

/// Open the synth window. With `screenshot`, draw about 120 frames, save a PNG there and quit.
#[cfg(not(target_os = "android"))]
pub fn run_desktop(screenshot: Option<std::path::PathBuf>) -> eframe::Result<()> {
    use eframe::egui;
    let mut vp = egui::ViewportBuilder::default()
        .with_inner_size([1240.0, 800.0])
        .with_min_inner_size([640.0, 420.0])
        .with_title("Klarum 2");
    if let Some(icon) = window_icon() {
        vp = vp.with_icon(icon);
    }
    if screenshot.is_some() {
        vp = vp.with_active(false);
        #[cfg(windows)]
        {
            vp = vp.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let opts = eframe::NativeOptions { viewport: vp, ..Default::default() };
    eframe::run_native("Klarum 2", opts, Box::new(move |cc| Ok(Box::new(ui::SynthApp::new(cc, screenshot)))))
}
