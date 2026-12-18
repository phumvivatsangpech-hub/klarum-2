//! MIDI input. Desktop: every MIDI input port (USB keyboards, and Bluetooth
//! keyboards once paired with the computer). Android: the Java side of the app
//! (MainActivity) opens USB and Bluetooth LE MIDI devices and passes their bytes here.
use crate::audio::Shared;
use std::sync::{Arc, OnceLock};

static SINK: OnceLock<Arc<Shared>> = OnceLock::new();

/// Where MIDI bytes from any platform go.
pub fn set_sink(shared: Arc<Shared>) {
    let _ = SINK.set(shared);
}
pub fn sink() -> Option<&'static Arc<Shared>> {
    SINK.get()
}

pub struct Midi {
    #[cfg(not(target_os = "android"))]
    conns: Vec<midir::MidiInputConnection<()>>,
    pub devices: Vec<String>,
    pub note: String,
}

impl Midi {
    pub fn new() -> Midi {
        Midi {
            #[cfg(not(target_os = "android"))]
            conns: vec![],
            devices: vec![],
            note: String::new(),
        }
    }

    #[cfg(not(target_os = "android"))]
    pub fn rescan(&mut self, shared: Arc<Shared>) {
        use midir::{Ignore, MidiInput};
        self.conns.clear();
        self.devices.clear();
        let probe = match MidiInput::new("WaveCraft probe") {
            Ok(m) => m,
            Err(e) => {
                self.note = format!("MIDI unavailable: {e}");
                return;
            }
        };
        let count = probe.ports().len();
        for i in 0..count {
            let Ok(mut mi) = MidiInput::new("WaveCraft") else { continue };
            mi.ignore(Ignore::SysexAndTime);
            let ports = mi.ports();
            let Some(port) = ports.get(i) else { continue };
            let name = mi.port_name(port).unwrap_or_else(|_| format!("MIDI {i}"));
            let sh = shared.clone();
            match mi.connect(port, "wavecraft-in", move |_ts, msg, _| sh.midi_bytes(msg), ()) {
                Ok(c) => {
                    self.conns.push(c);
                    self.devices.push(name);
                }
                Err(e) => self.devices.push(format!("{name} (busy: {e})")),
            }
        }
        self.note = if self.devices.is_empty() {
            "No MIDI input found. Plug in a USB keyboard, or pair a Bluetooth MIDI keyboard with the computer, then press Rescan.".into()
        } else {
            String::new()
        };
    }

    #[cfg(target_os = "android")]
    pub fn rescan(&mut self, _shared: Arc<Shared>) {
        let _ = crate::android::call_void("rescanMidi");
        self.refresh_android();
    }

    #[cfg(target_os = "android")]
    pub fn refresh_android(&mut self) {
        if let Some(s) = crate::android::call_string("getMidiStatus") {
            self.devices = s.lines().filter(|l| !l.trim().is_empty()).map(|l| l.to_string()).collect();
        }
    }

    /// Start looking for Bluetooth LE MIDI keyboards (Android).
    pub fn scan_bluetooth(&mut self) {
        #[cfg(target_os = "android")]
        {
            let _ = crate::android::call_void("startBleScan");
            self.note = "Scanning for Bluetooth MIDI keyboards for 10 seconds... switch the keyboard's Bluetooth on.".into();
        }
        #[cfg(not(target_os = "android"))]
        {
            self.note = "On a computer, pair the Bluetooth MIDI keyboard in the system's Bluetooth settings (or the Windows MIDI tool for BLE), then press Rescan.".into();
        }
    }
}

impl Default for Midi {
    fn default() -> Self { Self::new() }
}
