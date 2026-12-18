//! Android glue: entry point, calls into the Java activity, and the MIDI bridge.
#![cfg(target_os = "android")]
use jni::objects::{JByteArray, JClass, JObject, JString};
use jni::sys::jint;
use jni::{JNIEnv, JavaVM};

/// The MainActivity object (the general Android context is the Application, which doesn't
/// have the activity's methods).
static ACTIVITY: std::sync::OnceLock<usize> = std::sync::OnceLock::new();

fn activity_ptr() -> *mut std::ffi::c_void {
    match ACTIVITY.get() {
        Some(p) => *p as *mut std::ffi::c_void,
        None => ndk_context::android_context().context(),
    }
}

fn with_env<R>(f: impl FnOnce(&mut JNIEnv, &JObject) -> Option<R>) -> Option<R> {
    let ctx = ndk_context::android_context();
    let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let activity = unsafe { JObject::from_raw(activity_ptr().cast()) };
    let r = f(&mut env, &activity);
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    r
}

/// Call a `void name()` method on the activity.
pub fn call_void(name: &str) -> Option<()> {
    with_env(|env, act| env.call_method(act, name, "()V", &[]).ok().map(|_| ()))
}

/// Call a `String name()` method on the activity.
pub fn call_string(name: &str) -> Option<String> {
    with_env(|env, act| {
        let v = env.call_method(act, name, "()Ljava/lang/String;", &[]).ok()?.l().ok()?;
        if v.is_null() {
            return None;
        }
        let js = JString::from(v);
        let s: String = env.get_string(&js).ok()?.into();
        Some(s)
    })
}

/// Call a `String name(String, String, ...)` method on the activity.
pub fn call_strings(name: &str, args: &[&str]) -> Option<String> {
    with_env(|env, act| {
        let mut objs: Vec<JObject> = Vec::with_capacity(args.len());
        for a in args {
            objs.push(JObject::from(env.new_string(a).ok()?));
        }
        let sig = format!("({})Ljava/lang/String;", "Ljava/lang/String;".repeat(args.len()));
        let jargs: Vec<jni::objects::JValue> = objs.iter().map(jni::objects::JValue::Object).collect();
        let v = env.call_method(act, name, &sig, &jargs).ok()?.l().ok()?;
        if v.is_null() {
            return None;
        }
        let js = JString::from(v);
        let s: String = env.get_string(&js).ok()?.into();
        Some(s)
    })
}

/// Call a `String name()` method on the activity; on failure, say why (for the person to report).
pub fn call_checked(name: &str) -> Result<String, String> {
    let ctx = ndk_context::android_context();
    let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }.map_err(|e| format!("no Java VM: {e}"))?;
    let mut env = vm.attach_current_thread().map_err(|e| format!("can't reach Java: {e}"))?;
    let activity = unsafe { JObject::from_raw(activity_ptr().cast()) };
    let r = env.call_method(&activity, name, "()Ljava/lang/String;", &[]);
    if env.exception_check().unwrap_or(false) {
        let ex = env.exception_occurred().ok();
        let _ = env.exception_clear();
        let text = ex
            .and_then(|ex| env.call_method(&ex, "toString", "()Ljava/lang/String;", &[]).ok())
            .and_then(|v| v.l().ok())
            .and_then(|o| env.get_string(&JString::from(o)).ok().map(String::from))
            .unwrap_or_else(|| "unknown Java error".into());
        let _ = env.exception_clear();
        return Err(text);
    }
    let v = r.map_err(|e| e.to_string())?.l().map_err(|e| e.to_string())?;
    if v.is_null() {
        return Ok(String::new());
    }
    env.get_string(&JString::from(v)).map(String::from).map_err(|e| e.to_string())
}

/// Where a pick-and-copy of preset files stands: (times finished, first copied preset, message).
pub fn import_state() -> Option<(u64, String, String)> {
    let s = call_string("getImportState")?;
    let mut it = s.splitn(3, '|');
    let n = it.next()?.parse().ok()?;
    Some((n, it.next().unwrap_or("").to_string(), it.next().unwrap_or("").to_string()))
}

/// Folder the person can reach over USB (Android/data/<package>/files).
pub fn files_dir() -> Option<std::path::PathBuf> {
    call_string("getUserFolder").map(std::path::PathBuf::from)
}

/// Called by MainActivity for every MIDI packet from USB or Bluetooth devices.
#[no_mangle]
pub extern "system" fn Java_com_wavecraft_synth_MainActivity_nativeOnMidi(
    env: JNIEnv,
    _class: JClass,
    data: JByteArray,
    offset: jint,
    count: jint,
) {
    // A panic must not cross into Java (that aborts the app): catch it and drop the packet.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Ok(bytes) = env.convert_byte_array(&data) else { return };
        let start = (offset.max(0) as usize).min(bytes.len());
        let end = (start + count.max(0) as usize).min(bytes.len());
        if let Some(sh) = crate::midi::sink() {
            sh.midi_stream(&bytes[start..end]);
        }
    }));
}

#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    let _ = ACTIVITY.set(app.activity_as_ptr() as usize);
    let options = eframe::NativeOptions { android_app: Some(app), ..Default::default() };
    let _ = eframe::run_native("WaveCraft", options, Box::new(|cc| Ok(Box::new(crate::ui::SynthApp::new(cc, None)))));
}
