//! The few things each system does its own way: files, buzzing, sharing, the microphone.
#[cfg(target_os = "android")]
pub use android::*;
#[cfg(not(any(target_os = "android", target_os = "ios", target_arch = "wasm32")))]
pub use desktop::*;
#[cfg(target_os = "ios")]
pub use ios::*;
#[cfg(target_arch = "wasm32")]
pub use web::*;

#[cfg(not(target_arch = "wasm32"))]
mod files {
    use super::data_dir;
    use std::fs;
    use std::path::PathBuf;

    /// Recording names come from the save file, so never let one point outside the folder.
    pub fn path(name: &str) -> PathBuf {
        let safe: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')).collect();
        data_dir().join(safe.trim_start_matches('.'))
    }
    pub fn load(name: &str) -> Option<Vec<u8>> {
        fs::read(path(name)).ok()
    }
    /// Writes beside the old file and swaps, so a crash can't leave half a save.
    pub fn store(name: &str, data: &[u8]) -> bool {
        let _ = fs::create_dir_all(data_dir());
        let (to, tmp) = (path(name), path(&format!("{name}.new")));
        fs::write(&tmp, data).and_then(|_| fs::rename(&tmp, &to)).is_ok()
    }
    pub fn load_rec(name: &str, done: impl FnOnce(Option<Vec<u8>>) + 'static) {
        done(load(name));
    }
    pub fn remove_rec(name: &str) {
        let _ = fs::remove_file(path(name));
    }
    pub fn stray_recs(known: &[String]) -> Vec<(String, Vec<u8>)> {
        let Ok(dir) = fs::read_dir(data_dir()) else { return vec![] };
        dir.flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.starts_with("rec-") && n.ends_with(".wav") && !known.contains(n))
            .filter_map(|n| load(&n).map(|b| (n, b)))
            .collect()
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub use files::*;

/// Phones keep what they prepared for drawing until the app or the system is updated.
#[cfg(any(target_os = "android", target_os = "ios"))]
mod first {
    fn mark() -> (std::path::PathBuf, String) {
        (super::cache_dir().join("drawn"), format!("{} {}", env!("CARGO_PKG_VERSION"), super::system()))
    }
    pub fn first_draw() -> bool {
        let (file, now) = mark();
        std::fs::read_to_string(file).ok() != Some(now)
    }
    pub fn drawn() {
        let (file, now) = mark();
        let _ = std::fs::write(file, now);
    }
}
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod first {
    pub fn first_draw() -> bool {
        false
    }
    pub fn drawn() {}
}
pub use first::*;

#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
pub mod mic {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use std::sync::{Arc, Mutex};

    pub struct Mic {
        pub rate: u32,
        pub buf: Arc<Mutex<Vec<f32>>>,
        _stream: Option<cpal::Stream>,
    }

    impl Mic {
        pub fn open() -> Result<Mic, String> {
            let buf = Arc::new(Mutex::new(Vec::new()));
            if std::env::var_os("MECANOTES_SILENT").is_some() {
                return Ok(Mic { rate: 48_000, buf, _stream: None });
            }
            let dev = cpal::default_host().default_input_device().ok_or("No microphone found")?;
            let cfg = dev.default_input_config().map_err(|e| e.to_string())?;
            let (rate, ch, fmt) = (cfg.sample_rate(), cfg.channels() as usize, cfg.sample_format());
            let c: cpal::StreamConfig = cfg.into();
            macro_rules! build {
                ($t:ty, $f:expr) => {{
                    let b = buf.clone();
                    dev.build_input_stream(
                        c,
                        move |d: &[$t], _: &_| {
                            let mut b = b.lock().unwrap_or_else(|e| e.into_inner());
                            b.extend(d.chunks(ch).map(|f| f.iter().map(|&s| $f(s)).sum::<f32>() / ch as f32));
                        },
                        |e| eprintln!("microphone: {e}"),
                        None,
                    )
                }};
            }
            let s = match fmt {
                cpal::SampleFormat::F32 => build!(f32, |s: f32| s),
                cpal::SampleFormat::I16 => build!(i16, |s: i16| s as f32 / 32768.0),
                cpal::SampleFormat::I32 => build!(i32, |s: i32| s as f32 / 2_147_483_648.0),
                f => return Err(format!("Microphone format {f} isn't supported")),
            }
            .map_err(|e| e.to_string())?;
            s.play().map_err(|e| e.to_string())?;
            Ok(Mic { rate, buf, _stream: Some(s) })
        }
        pub fn take(&self) -> Vec<f32> {
            std::mem::take(&mut *self.buf.lock().unwrap_or_else(|e| e.into_inner()))
        }
    }
}

/// What the sound is for. Only iOS cares: it decides whether the mute switch counts and whether the microphone may open.
#[derive(Clone, Copy, PartialEq)]
pub enum Sound {
    Clicks,
    Tape,
    Record,
}
#[cfg(not(target_os = "ios"))]
pub fn sound_for(_: Sound) {}

#[cfg(target_os = "ios")]
mod ios {
    use super::Sound;
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_avf_audio::*;
    use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, NSString};
    use objc2_ui_kit::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicI64, Ordering};

    /// Shows up in the Files app, so recordings can be taken out.
    pub fn data_dir() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Documents/Mecanotes")
    }
    pub fn cache_dir() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Library/Caches")
    }
    pub fn system() -> String {
        objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersionString().to_string()
    }

    pub fn buzz(ms: &[u64], strength: u8) {
        let mut at = 0;
        for (i, &m) in ms.iter().enumerate() {
            if i % 2 == 0 {
                let level = ((0.25 + m as f64 * 0.045) * (0.7 + 0.35 * strength as f64)).min(1.0);
                let style = if m <= 9 { UIImpactFeedbackStyle::Rigid } else { UIImpactFeedbackStyle::Medium };
                let hit = move || {
                    let Some(mtm) = MainThreadMarker::new() else { return };
                    #[allow(deprecated)]
                    let g = UIImpactFeedbackGenerator::initWithStyle(UIImpactFeedbackGenerator::alloc(mtm), style);
                    g.impactOccurredWithIntensity(level);
                };
                if at == 0 { hit() } else { slint::Timer::single_shot(std::time::Duration::from_millis(at), hit) }
            }
            at += m;
        }
    }

    pub fn copy(text: &str) -> bool {
        unsafe { UIPasteboard::generalPasteboard().setString(Some(&NSString::from_str(text))) };
        true
    }

    fn top(mtm: MainThreadMarker) -> Option<Retained<UIViewController>> {
        #[allow(deprecated)]
        let windows = UIApplication::sharedApplication(mtm).windows();
        let mut vc = windows.iter().find_map(|w| w.rootViewController())?;
        while let Some(next) = vc.presentedViewController() {
            vc = next;
        }
        Some(vc)
    }

    pub const HAS_SHARE: bool = true;
    pub fn share(_title: &str, text: &str) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let Some(vc) = top(mtm) else { return };
        let item: Retained<AnyObject> = NSString::from_str(text).into();
        let items = NSArray::from_retained_slice(&[item]);
        let sheet = unsafe { UIActivityViewController::initWithActivityItems_applicationActivities(UIActivityViewController::alloc(mtm), &items, None) };
        // An iPad shows this as a bubble and insists on knowing where from
        if let (Some(p), Some(v)) = (sheet.popoverPresentationController(), vc.view()) {
            let b = v.bounds();
            p.setSourceView(Some(&v));
            p.setSourceRect(NSRect::new(NSPoint::new(b.size.width / 2.0, b.size.height - 120.0), NSSize::new(1.0, 1.0)));
        }
        vc.presentViewController_animated_completion(&sheet, true, None);
    }

    /// Asks the first time, and says whether recording can start now.
    #[allow(deprecated)]
    pub fn mic_allowed() -> bool {
        unsafe {
            let s = AVAudioSession::sharedInstance();
            if s.recordPermission() == AVAudioSessionRecordPermission::Granted {
                return true;
            }
            s.requestRecordPermission(&RcBlock::new(|_: Bool| {}));
            false
        }
    }

    pub fn sound_for(what: Sound) {
        unsafe {
            let s = AVAudioSession::sharedInstance();
            let (cat, opts) = match what {
                Sound::Clicks => (AVAudioSessionCategoryAmbient, AVAudioSessionCategoryOptions::MixWithOthers),
                Sound::Tape => (AVAudioSessionCategoryPlayback, AVAudioSessionCategoryOptions::empty()),
                Sound::Record => (AVAudioSessionCategoryPlayAndRecord, AVAudioSessionCategoryOptions::DefaultToSpeaker | AVAudioSessionCategoryOptions::AllowBluetoothA2DP),
            };
            let Some(cat) = cat else { return };
            if let Err(e) = s.setCategory_withOptions_error(cat, opts).and_then(|_| s.setActive_error(true)) {
                eprintln!("audio session: {e}");
            }
        }
    }

    pub fn keep_awake(on: bool) {
        if let Some(mtm) = MainThreadMarker::new() {
            UIApplication::sharedApplication(mtm).setIdleTimerDisabled(on);
        }
    }
    pub fn secure(_: bool) {}

    /// Called a few times a second. iOS freezes an app that is out of sight, so a gap means it was away.
    pub fn away_for() -> Option<i64> {
        static LAST: AtomicI64 = AtomicI64::new(0);
        let now = crate::model::now();
        let gap = now - LAST.swap(now, Ordering::Relaxed);
        (gap >= 3 && gap < now).then_some(gap)
    }
    pub const TOUCH: bool = true;
}

#[cfg(not(any(target_os = "android", target_os = "ios", target_arch = "wasm32")))]
mod desktop {
    use std::path::PathBuf;

    pub fn data_dir() -> PathBuf {
        let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        if let Some(d) = var("MECANOTES_DIR") {
            return d;
        }
        if cfg!(windows) {
            return var("APPDATA").unwrap_or_default().join("Mecanotes");
        }
        let home = var("HOME").unwrap_or_default();
        if cfg!(target_os = "macos") {
            return home.join("Library/Application Support/Mecanotes");
        }
        var("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share")).join("mecanotes")
    }
    pub fn buzz(_: &[u64], _: u8) {}
    /// False means: use the window's own clipboard instead.
    pub fn copy(_: &str) -> bool {
        false
    }
    pub const HAS_SHARE: bool = false;
    pub fn share(_: &str, _: &str) {}
    pub fn mic_allowed() -> bool {
        true
    }
    pub fn keep_awake(_: bool) {}
    pub fn secure(_: bool) {}
    pub fn away_for() -> Option<i64> {
        None
    }
    pub const TOUCH: bool = false;
}

/// Android's own recorder. cpal's AAudio input asks for the voice recognition source, which is quiet on purpose,
/// and gave a Motorola Razr 60 Ultra nothing at all.
#[cfg(target_os = "android")]
pub mod mic {
    use jni::objects::JValue;
    use jni::{JNIEnv, JavaVM};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread::JoinHandle;

    pub struct Mic {
        pub rate: u32,
        buf: Arc<Mutex<Vec<f32>>>,
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    const SOURCE_MIC: i32 = 1;
    const MONO: i32 = 16;
    const PCM16: i32 = 2;

    fn record(env: &mut JNIEnv, buf: &Mutex<Vec<f32>>, stop: &AtomicBool, ready: &mpsc::Sender<Result<u32, String>>) -> jni::errors::Result<()> {
        let class = env.find_class("android/media/AudioRecord")?;
        for rate in [48_000, 44_100, 16_000] {
            let min = env.call_static_method(&class, "getMinBufferSize", "(III)I", &[rate.into(), MONO.into(), PCM16.into()])?.i()?;
            if min <= 0 {
                continue;
            }
            // Room for a quarter of a second, so a busy moment drops nothing
            let bytes = min.max(rate / 2);
            let args: [JValue; 5] = [SOURCE_MIC.into(), rate.into(), MONO.into(), PCM16.into(), bytes.into()];
            let rec = env.new_object(&class, "(IIIII)V", &args)?;
            if env.call_method(&rec, "getState", "()I", &[])?.i()? != 1 {
                env.call_method(&rec, "release", "()V", &[])?;
                continue;
            }
            env.call_method(&rec, "startRecording", "()V", &[])?;
            if env.call_method(&rec, "getRecordingState", "()I", &[])?.i()? != 3 {
                env.call_method(&rec, "release", "()V", &[])?;
                break;
            }
            let _ = ready.send(Ok(rate as u32));
            let n = rate / 50;
            let chunk = env.new_short_array(n)?;
            let mut s = vec![0i16; n as usize];
            while !stop.load(Ordering::Relaxed) {
                let got = env.call_method(&rec, "read", "([SII)I", &[(&chunk).into(), 0.into(), n.into()])?.i()?;
                if got <= 0 {
                    eprintln!("microphone: read gave {got}");
                    break;
                }
                let s = &mut s[..got as usize];
                env.get_short_array_region(&chunk, 0, s)?;
                buf.lock().unwrap_or_else(|e| e.into_inner()).extend(s.iter().map(|&x| x as f32 / 32768.0));
            }
            env.call_method(&rec, "stop", "()V", &[])?;
            env.call_method(&rec, "release", "()V", &[])?;
            return Ok(());
        }
        let _ = ready.send(Err("no recorder would start".into()));
        Ok(())
    }

    impl Mic {
        pub fn open() -> Result<Mic, String> {
            let vm = super::android::vm().ok_or("no Java")?;
            let (buf, stop) = (Arc::new(Mutex::new(Vec::new())), Arc::new(AtomicBool::new(false)));
            let (tx, rx) = mpsc::channel();
            let (b, s) = (buf.clone(), stop.clone());
            let thread = std::thread::spawn(move || {
                let vm: JavaVM = vm;
                let Ok(mut env) = vm.attach_current_thread() else { return };
                if let Err(e) = record(&mut env, &b, &s, &tx) {
                    let _ = env.exception_describe();
                    let _ = env.exception_clear();
                    let _ = tx.send(Err(e.to_string()));
                }
            });
            // Dropping `mic` on any early return stops and joins the thread
            let mut mic = Mic { rate: 0, buf, stop, thread: Some(thread) };
            mic.rate = rx.recv_timeout(std::time::Duration::from_secs(3)).map_err(|_| "the recorder didn't answer".to_string())??;
            Ok(mic)
        }
        pub fn take(&self) -> Vec<f32> {
            std::mem::take(&mut *self.buf.lock().unwrap_or_else(|e| e.into_inner()))
        }
    }

    impl Drop for Mic {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }
}

#[cfg(target_os = "android")]
mod android {
    use jni::objects::{JObject, JValue};
    use jni::{JNIEnv, JavaVM};
    use slint::android::AndroidApp;
    use slint::android::android_activity::WindowManagerFlags;
    use std::path::PathBuf;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicI64, Ordering};

    pub static APP: OnceLock<AndroidApp> = OnceLock::new();
    pub static LEFT: AtomicI64 = AtomicI64::new(0);
    static BACK: AtomicI64 = AtomicI64::new(-1);

    pub fn paused() {
        LEFT.store(crate::model::now(), Ordering::Relaxed);
    }
    pub fn resumed() {
        let l = LEFT.swap(0, Ordering::Relaxed);
        if l > 0 {
            BACK.store((crate::model::now() - l).max(0), Ordering::Relaxed);
        }
    }
    /// Seconds spent away, once, after coming back.
    pub fn away_for() -> Option<i64> {
        let b = BACK.swap(-1, Ordering::Relaxed);
        (b >= 0).then_some(b)
    }

    pub fn data_dir() -> PathBuf {
        APP.get().and_then(|a| a.internal_data_path()).unwrap_or_default()
    }
    pub fn cache_dir() -> PathBuf {
        data_dir()
    }
    pub fn system() -> String {
        String::new()
    }

    pub fn vm() -> Option<JavaVM> {
        // Safe: the pointer belongs to the running app and lives as long as the process
        unsafe { JavaVM::from_raw(APP.get()?.vm_as_ptr().cast()) }.ok()
    }

    fn with<R>(f: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<R>) -> Option<R> {
        let app = APP.get()?;
        let vm = vm()?;
        // Safe: it belongs to the running activity and outlives this call
        let act = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
        let mut env = vm.attach_current_thread_permanently().ok()?;
        let r = env.with_local_frame(24, |env| f(env, &act));
        if r.is_err() {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
        }
        r.ok()
    }

    /// `ms` alternates buzz and pause. Uses the phone's crisp tick effects where it has them.
    pub fn buzz(ms: &[u64], strength: u8) {
        with(|env, act| {
            let name = env.new_string("vibrator")?;
            let v = env.call_method(act, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;", &[(&name).into()])?.l()?;
            let ve = env.find_class("android/os/VibrationEffect")?;
            let sdk = env.get_static_field("android/os/Build$VERSION", "SDK_INT", "I")?.i()?;
            if sdk >= 31 {
                // PRIMITIVE_LOW_TICK 8, TICK 7, CLICK 1
                let prims = env.new_int_array(3)?;
                env.set_int_array_region(&prims, 0, &[1, 7, 8])?;
                if env.call_method(&v, "areAllPrimitivesSupported", "([I)Z", &[(&prims).into()])?.z()? {
                    let comp = env.call_static_method(&ve, "startComposition", "()Landroid/os/VibrationEffect$Composition;", &[])?.l()?;
                    let mut gap = 0;
                    for (i, &m) in ms.iter().enumerate() {
                        if i % 2 == 1 {
                            gap = m as i32;
                            continue;
                        }
                        let id = if m <= 4 { 8 } else if m <= 9 { 7 } else { 1 };
                        let scale = ((0.3 + m as f32 * 0.04) * (0.7 + 0.35 * strength as f32)).min(1.0);
                        env.call_method(&comp, "addPrimitive", "(IFI)Landroid/os/VibrationEffect$Composition;", &[id.into(), scale.into(), gap.into()])?;
                    }
                    let fx = env.call_method(&comp, "compose", "()Landroid/os/VibrationEffect;", &[])?.l()?;
                    return env.call_method(&v, "vibrate", "(Landroid/os/VibrationEffect;)V", &[(&fx).into()]).map(|_| ());
                }
            }
            let mut times = vec![0i64];
            times.extend(ms.iter().map(|&m| m as i64));
            let amps: Vec<i32> = (0..times.len()).map(|i| if i % 2 == 1 { 70 + 60 * strength as i32 } else { 0 }).collect();
            let t = env.new_long_array(times.len() as i32)?;
            env.set_long_array_region(&t, 0, &times)?;
            let a = env.new_int_array(amps.len() as i32)?;
            env.set_int_array_region(&a, 0, &amps)?;
            let fx = env.call_static_method(&ve, "createWaveform", "([J[II)Landroid/os/VibrationEffect;", &[(&t).into(), (&a).into(), (-1i32).into()])?.l()?;
            env.call_method(&v, "vibrate", "(Landroid/os/VibrationEffect;)V", &[(&fx).into()]).map(|_| ())
        });
    }

    pub fn copy(text: &str) -> bool {
        with(|env, act| {
            let name = env.new_string("clipboard")?;
            let cm = env.call_method(act, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;", &[(&name).into()])?.l()?;
            let (label, t) = (env.new_string("Mecanotes")?, env.new_string(text)?);
            let clip = env
                .call_static_method("android/content/ClipData", "newPlainText", "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;", &[(&label).into(), (&t).into()])?
                .l()?;
            env.call_method(&cm, "setPrimaryClip", "(Landroid/content/ClipData;)V", &[(&clip).into()]).map(|_| ())
        })
        .is_some()
    }

    pub const HAS_SHARE: bool = true;
    pub fn share(title: &str, text: &str) {
        with(|env, act| {
            fn s<'a>(env: &mut JNIEnv<'a>, x: &str) -> jni::errors::Result<JObject<'a>> {
                env.new_string(x).map(JObject::from)
            }
            let action = s(env, "android.intent.action.SEND")?;
            let i = env.new_object("android/content/Intent", "(Ljava/lang/String;)V", &[(&action).into()])?;
            let mime = s(env, "text/plain")?;
            env.call_method(&i, "setType", "(Ljava/lang/String;)Landroid/content/Intent;", &[(&mime).into()])?;
            for (k, v) in [("android.intent.extra.SUBJECT", title), ("android.intent.extra.TEXT", text)] {
                let (k, v) = (s(env, k)?, s(env, v)?);
                env.call_method(&i, "putExtra", "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;", &[(&k).into(), (&v).into()])?;
            }
            let c = env
                .call_static_method("android/content/Intent", "createChooser", "(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;", &[(&i).into(), JValue::Object(&JObject::null())])?
                .l()?;
            env.call_method(act, "startActivity", "(Landroid/content/Intent;)V", &[(&c).into()]).map(|_| ())
        });
    }

    /// Asks the first time, and says whether recording can start now.
    pub fn mic_allowed() -> bool {
        with(|env, act| {
            let p = env.new_string("android.permission.RECORD_AUDIO")?;
            if env.call_method(act, "checkSelfPermission", "(Ljava/lang/String;)I", &[(&p).into()])?.i()? == 0 {
                return Ok(true);
            }
            let arr = env.new_object_array(1, "java/lang/String", &p)?;
            env.call_method(act, "requestPermissions", "([Ljava/lang/String;I)V", &[(&arr).into(), 1i32.into()])?;
            Ok(false)
        })
        .unwrap_or(false)
    }

    fn flag(f: WindowManagerFlags, on: bool) {
        if let Some(a) = APP.get() {
            if on { a.set_window_flags(f, WindowManagerFlags::empty()) } else { a.set_window_flags(WindowManagerFlags::empty(), f) }
        }
    }
    pub fn keep_awake(on: bool) {
        flag(WindowManagerFlags::KEEP_SCREEN_ON, on);
    }
    pub fn secure(on: bool) {
        flag(WindowManagerFlags::SECURE, on);
    }
    pub const TOUCH: bool = true;
}

#[cfg(target_arch = "wasm32")]
mod web {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen(module = "/web/platform.js")]
    extern "C" {
        fn js_get(k: &str) -> Option<String>;
        fn js_set(k: &str, v: &str) -> bool;
        fn js_rec_put(k: &str, v: &[u8]);
        fn js_rec_get(k: &str, done: JsValue);
        fn js_rec_del(k: &str);
        fn js_buzz(ms: &[u32]);
        fn js_copy(t: &str);
        fn js_can_share() -> bool;
        fn js_share(title: &str, t: &str);
        fn js_mic_start();
        fn js_mic_stop();
        fn js_mic_rate() -> u32;
        fn js_mic_state() -> i32;
        fn js_mic_take() -> Vec<f32>;
        fn js_awake(on: bool);
        fn js_touch() -> bool;
    }

    pub fn load(name: &str) -> Option<Vec<u8>> {
        js_get(name).map(String::into_bytes)
    }
    /// Recordings go to IndexedDB; the notes are small enough for local storage.
    pub fn store(name: &str, data: &[u8]) -> bool {
        if name.ends_with(".wav") {
            js_rec_put(name, data);
            return true;
        }
        std::str::from_utf8(data).is_ok_and(|t| js_set(name, t))
    }
    pub fn load_rec(name: &str, done: impl FnOnce(Option<Vec<u8>>) + 'static) {
        js_rec_get(name, Closure::once_into_js(move |v: Option<js_sys::Uint8Array>| done(v.map(|v| v.to_vec()))));
    }
    pub fn remove_rec(name: &str) {
        js_rec_del(name);
    }
    /// The browser only stores finished recordings.
    pub fn stray_recs(_: &[String]) -> Vec<(String, Vec<u8>)> {
        vec![]
    }
    pub fn buzz(ms: &[u64], _: u8) {
        js_buzz(&ms.iter().map(|&m| m as u32).collect::<Vec<_>>());
    }
    pub fn copy(t: &str) -> bool {
        js_copy(t);
        true
    }
    pub fn has_share() -> bool {
        js_can_share()
    }
    pub fn share(title: &str, t: &str) {
        js_share(title, t);
    }
    pub fn mic_allowed() -> bool {
        true
    }
    pub fn keep_awake(on: bool) {
        js_awake(on);
    }
    pub fn secure(_: bool) {}
    pub fn away_for() -> Option<i64> {
        None
    }
    pub fn touch() -> bool {
        js_touch()
    }

    pub mod mic {
        use super::*;
        pub struct Mic {
            pub rate: u32,
        }
        impl Mic {
            pub fn open() -> Result<Mic, String> {
                js_mic_start();
                Ok(Mic { rate: js_mic_rate() })
            }
            pub fn take(&self) -> Vec<f32> {
                js_mic_take()
            }
            /// True once the browser has said no.
            pub fn refused(&self) -> bool {
                js_mic_state() < 0
            }
        }
        impl Drop for Mic {
            fn drop(&mut self) {
                js_mic_stop();
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn has_share() -> bool {
    HAS_SHARE
}
#[cfg(not(target_arch = "wasm32"))]
pub fn touch() -> bool {
    TOUCH
}
#[cfg(not(target_arch = "wasm32"))]
impl mic::Mic {
    pub fn refused(&self) -> bool {
        false
    }
}
