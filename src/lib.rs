//! Mecanotes: notes, recordings and lists, with springs, cogs and small clicks.
mod app;
mod audio;
mod model;
mod platform;
mod settings;
mod shapes;

mod ui {
    slint::include_modules!();
}

pub fn run() {
    if let Err(e) = app::start() {
        eprintln!("Mecanotes could not open a window: {e}");
        #[cfg(not(target_arch = "wasm32"))]
        std::process::exit(1);
    }
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn web_main() {
    console_error_panic_hook::set_once();
    run();
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    use slint::android::android_activity::{MainEvent, PollEvent};
    let _ = platform::APP.set(app.clone());
    slint::android::init_with_event_listener(app, |e| match e {
        PollEvent::Main(MainEvent::Pause) => {
            platform::paused();
            app::flush();
        }
        PollEvent::Main(MainEvent::Resume { .. }) => platform::resumed(),
        _ => {}
    })
    .expect("Android window");
    run();
    // Android may keep the process and start a new activity in it, but the window system here can only be set up once
    // Not process::exit: that tears down Android's own drawing threads while they still run.
    unsafe extern "C" {
        fn _exit(code: i32) -> !;
    }
    unsafe { _exit(0) }
}
