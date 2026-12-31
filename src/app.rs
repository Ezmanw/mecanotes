//! Ties the saved state to the window: every tap arrives in `act`, every frame in `frame`.
use crate::audio::{self, Audio, Shaper};
use crate::model::*;
use crate::platform::{self, Sound, mic::Mic};
use crate::settings::{self, Kind, Settings};
use crate::shapes;
use crate::ui::{App as Ui, ListRow, Main, NoteCard, Person as UiPerson, SetGroup, Setting, ShareRow};
use serde_json::{Value, json};
use slint::{ComponentHandle, Global, Model, ModelRc, SharedString, VecModel, Weak};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use web_time::Instant;

const SAVE: &str = "notes.json";
/// The cog rolls this far, turning one and a half times: 18 teeth.
const TRAVEL: f32 = 250.0;
const PITCH: f32 = TRAVEL / 18.0;
const WAVE_BARS: usize = 56;
/// Phones prepare each kind of drawing the first time it shows, which takes long enough to see. So after an install or an
/// update the app draws every screen behind a cover first, at rest and in the middle of a move.
const WARM: u8 = 7;

enum Undo {
    Note(i32),
    List(usize, List),
    Items(usize, Vec<Item>),
}

#[derive(Default)]
struct Recorder {
    on: bool,
    mic: Option<Mic>,
    shaper: Option<Shaper>,
    rate: u32,
    file: String,
    sink: Option<Sink>,
    secs: f32,
    peaks: Vec<f32>,
    marks: Vec<f32>,
    count: u8,
    count_at: f32,
    level: f32,
    fake: f32,
    flush_in: f32,
    /// Time since the microphone opened, and the loudest sound since then
    open_for: f32,
    heard: f32,
}

/// Recordings go straight to disk so a long one can't fill memory; the browser has no files, so there it stays in memory.
enum Sink {
    #[cfg(not(target_arch = "wasm32"))]
    File(hound::WavWriter<std::io::BufWriter<std::fs::File>>),
    #[cfg(target_arch = "wasm32")]
    Mem(Vec<i16>),
}

impl Sink {
    fn open(_name: &str, _rate: u32) -> Option<Sink> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = std::fs::create_dir_all(platform::data_dir());
            hound::WavWriter::create(platform::path(_name), spec(_rate)).ok().map(Sink::File)
        }
        #[cfg(target_arch = "wasm32")]
        Some(Sink::Mem(vec![]))
    }
    fn push(&mut self, d: &[i16]) -> bool {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Sink::File(w) => d.iter().all(|&s| w.write_sample(s).is_ok()),
            #[cfg(target_arch = "wasm32")]
            Sink::Mem(v) => {
                v.extend_from_slice(d);
                true
            }
        }
    }
    fn flush(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        match self {
            Sink::File(w) => {
                let _ = w.flush();
            }
        }
    }
    fn close(self, _name: &str, _rate: u32) -> bool {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Sink::File(w) => w.finalize().is_ok(),
            #[cfg(target_arch = "wasm32")]
            Sink::Mem(v) => {
                let mut c = std::io::Cursor::new(vec![]);
                let ok = hound::WavWriter::new(&mut c, spec(_rate)).and_then(|mut w| {
                    for s in v {
                        w.write_sample(s)?;
                    }
                    w.finalize()
                });
                ok.is_ok() && platform::store(_name, &c.into_inner())
            }
        }
    }
}

fn spec(rate: u32) -> hound::WavSpec {
    hound::WavSpec { channels: 1, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int }
}

#[derive(Default)]
struct Side {
    open: bool,
    pos: f32,
    vel: f32,
    tooth: i32,
}

struct App {
    win: Weak<Main>,
    st: State,
    set: Settings,
    audio: Audio,
    last: Instant,
    last_back: Instant,
    dirty: Option<Instant>,
    // motion
    t: f32,
    kick: f32,
    kick_v: f32,
    reel: f32,
    side: Side,
    dial: Option<(f32, f32)>,
    scroll: f32,
    // view
    tab: i32,
    filter: i32,
    find: String,
    searching: bool,
    menu: bool,
    width: f32,
    wide: bool,
    cols: Vec<Rc<VecModel<NoteCard>>>,
    rows: Rc<VecModel<ListRow>>,
    wave: Rc<VecModel<f32>>,
    wave_at: f32,
    groups: Rc<VecModel<SetGroup>>,
    open_groups: HashSet<String>,
    set_find: String,
    edit: Option<i32>,
    list_edit: bool,
    sheet: Option<usize>,
    who: Vec<i32>,
    can_edit: bool,
    snack_left: f32,
    undo: Option<Undo>,
    armed: Option<(String, Instant)>,
    // tape
    rec: Recorder,
    tape: Option<(i32, Arc<Vec<i16>>, u32)>,
    playing: bool,
    paused_at: f32,
    // PIN: digits so far, the first try when setting one, and whether one is being set
    pin: String,
    pin_first: Option<String>,
    pin_set: bool,
    /// Frames left behind the cover
    warm: u8,
    bench: (Instant, usize, Vec<(f32, f32)>, Vec<String>),
}

type Shared = Rc<RefCell<App>>;

thread_local! { static CURRENT: RefCell<Option<Shared>> = const { RefCell::new(None) }; }

/// Saves right away, for when the system is about to put the app away.
#[allow(dead_code)]
pub fn flush() {
    CURRENT.with(|c| {
        if let Some(a) = c.borrow().as_ref() {
            if let Ok(mut a) = a.try_borrow_mut() {
                // Android mutes the microphone of an app nobody can see
                if a.rec.on {
                    a.pause_rec();
                }
                a.save_now();
            }
        }
    });
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

fn pin_hash(p: &str) -> String {
    let h = p.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    format!("{h:x}")
}

pub fn start() -> Result<(), slint::PlatformError> {
    platform::sound_for(Sound::Clicks);
    let win = Main::new()?;
    let st: State = match platform::load(SAVE) {
        Some(b) => serde_json::from_slice(&b).unwrap_or_else(|e| {
            // Never write over notes that couldn't be read
            eprintln!("notes.json is damaged ({e}); keeping it as notes-damaged.json");
            platform::store("notes-damaged.json", &b);
            State::default()
        }),
        None => State::default(),
    };
    let rows = Rc::new(VecModel::default());
    let wave = Rc::new(VecModel::from(vec![0.04; WAVE_BARS]));
    let groups = Rc::new(VecModel::default());
    let warm = if bench_new() { WARM } else { 0 };
    let app = Rc::new(RefCell::new(App {
        win: win.as_weak(),
        st,
        set: Settings { sections: settings::all() },
        audio: Audio::new(),
        last: Instant::now(),
        last_back: Instant::now(),
        dirty: None,
        t: 0.0,
        kick: 0.0,
        kick_v: 0.0,
        reel: 0.0,
        side: Side::default(),
        dial: None,
        scroll: 0.0,
        tab: 0,
        filter: 0,
        find: String::new(),
        searching: false,
        menu: false,
        width: 412.0,
        wide: false,
        cols: vec![],
        rows: rows.clone(),
        wave: wave.clone(),
        wave_at: 0.0,
        groups: groups.clone(),
        open_groups: HashSet::from(["Look".to_string()]),
        set_find: String::new(),
        edit: None,
        list_edit: false,
        sheet: None,
        who: vec![],
        can_edit: true,
        snack_left: 0.0,
        undo: None,
        armed: None,
        rec: Recorder::default(),
        tape: None,
        playing: false,
        paused_at: 0.0,
        pin: String::new(),
        pin_first: None,
        pin_set: false,
        warm,
        bench: (Instant::now(), 0, vec![], vec![]),
    }));

    let ui = Ui::get(&win);
    ui.set_cookie9(shapes::cookie(9).into());
    ui.set_cookie12(shapes::cookie(12).into());
    ui.set_cookie6(shapes::cookie(6).into());
    ui.set_clover(shapes::cookie(4).into());
    ui.set_gear18(shapes::gear(18).into());
    ui.set_gear12(shapes::gear(12).into());
    ui.set_gear8(shapes::gear(8).into());
    ui.set_cog(shapes::cog().into());
    ui.set_hub(shapes::hub().into());
    ui.set_rack(shapes::rack(338.0, PITCH, 44.0).into());
    ui.set_rows(ModelRc::from(rows));
    ui.set_wave(ModelRc::from(wave));
    ui.set_groups(ModelRc::from(groups));
    ui.set_has_share_sheet(platform::has_share());
    ui.set_touch(platform::touch());
    ui.set_warm((warm > 0) as i32);
    ui.set_cached(std::env::var("MECANOTES_BENCH").map_or(true, |v| v != "old"));

    macro_rules! hook {
        ($set:ident, |$a:ident $(, $p:ident)*| $body:expr) => {{
            let app = app.clone();
            ui.$set(move |$($p),*| {
                // Browsers can call back in the middle of something the app itself set off. Then it waits its turn.
                if let Ok(mut $a) = app.try_borrow_mut() {
                    $body;
                    return;
                }
                let app = app.clone();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    let mut $a = app.borrow_mut();
                    $body;
                });
            });
        }};
    }
    hook!(on_act, |a, name, n, s| a.act(&name, n, &s));
    hook!(on_fx, |a, name| a.fx(&name));
    hook!(on_frame, |a| a.frame());
    hook!(on_resized, |a, w, wide| a.resized(w, wide));
    hook!(on_dial, |a, what, x, y| a.dial(&what, x, y));
    hook!(on_set_num, |a, key, v| a.set_num(&key, v as f64));
    hook!(on_edited, |a, what, v| a.edited(&what, &v));

    {
        let mut a = app.borrow_mut();
        a.recover();
        a.sweep();
        a.apply();
        a.draw_all();
        let tab = match a.pick("start").as_str() {
            "Record" => 1,
            "Lists" => 2,
            "Shared" => 3,
            _ => 0,
        };
        a.set_tab(tab);
        if a.on("resume") && tab == 0 {
            if let Some(id) = a.st.last_note {
                a.open(id, None);
            }
        }
        if a.st.settings.contains_key("pin") {
            a.lock(false);
        }
    }
    CURRENT.with(|c| *c.borrow_mut() = Some(app.clone()));

    // Saves shortly after the last change, and takes care of things when nothing is drawing
    let timer = slint::Timer::default();
    let a2 = app.clone();
    timer.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(400), move || {
        if let Ok(mut a) = a2.try_borrow_mut() {
            if a.dirty.is_some_and(|d| d.elapsed().as_millis() > 350) {
                a.save_now();
            }
            // A minimised window stops drawing, but the tape has to keep turning
            if a.last.elapsed().as_millis() > 300 && (a.rec.on || a.playing) {
                a.frame();
            }
            if let Some(s) = platform::away_for() {
                a.came_back(s);
            }
        }
    });

    #[cfg(target_arch = "wasm32")]
    {
        // The event loop hands control back to the browser, so nothing here may be dropped
        std::mem::forget(timer);
        let r = win.run();
        std::mem::forget(win);
        return r;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let r = win.run();
        app.borrow_mut().leave();
        r
    }
}

impl App {
    fn ui<R>(&self, f: impl FnOnce(Ui) -> R) -> Option<R> {
        self.win.upgrade().map(|w| f(Ui::get(&w)))
    }

    // ---------- settings ----------
    fn on(&self, k: &str) -> bool {
        self.set.get(&self.st, k).as_bool().unwrap_or(false)
    }
    fn num(&self, k: &str) -> f64 {
        self.set.get(&self.st, k).as_f64().unwrap_or(0.0)
    }
    fn pick(&self, k: &str) -> String {
        self.set.get(&self.st, k).as_str().unwrap_or("").to_string()
    }
    fn put(&mut self, k: &str, v: Value) {
        self.st.settings.insert(k.into(), v);
        self.touch();
    }
    fn touch(&mut self) {
        self.dirty = Some(Instant::now());
    }
    fn save_now(&mut self) {
        if self.dirty.take().is_none() {
            return;
        }
        match serde_json::to_vec(&self.st) {
            Ok(b) if platform::store(SAVE, &b) => {}
            _ => self.snack("Couldn't save. Is the disk full?", None),
        }
    }
    fn bin_days(&self) -> Option<i64> {
        match self.pick("bin").as_str() {
            "7 days" => Some(7),
            "30 days" => Some(30),
            _ => None,
        }
    }
    /// The app is closing: keep whatever was being recorded or written.
    fn leave(&mut self) {
        if self.rec.secs > 0.0 {
            self.save_rec();
        }
        let resume = self.edit;
        self.finish_edit();
        self.st.last_note = resume.filter(|id| self.st.note(*id).is_some_and(|n| n.deleted.is_none()));
        self.touch();
        self.save_now();
    }
    /// Recordings on disk that no note knows about were cut off by a crash. Bring them back.
    fn recover(&mut self) {
        for (file, bytes) in platform::stray_recs(&self.st.notes.iter().filter_map(|n| n.rec.as_ref()).map(|r| r.file.clone()).collect::<Vec<_>>()) {
            let Some((d, rate)) = audio::read_wav(&bytes).filter(|(d, _)| !d.is_empty()) else { continue };
            let peaks: Vec<f32> = d.chunks(1024).map(|c| c.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0).collect();
            let id = self.new_note();
            if let Some(n) = self.st.note_mut(id) {
                n.title = "Recovered recording".into();
                n.rec = Some(Rec { file, secs: d.len() as f32 / rate.max(1) as f32, wave: audio::bars(&peaks, 48), marks: vec![] });
            }
        }
    }
    fn sweep(&mut self) {
        let d = self.bin_days();
        let gone = self.st.sweep(d);
        if !gone.is_empty() {
            gone.iter().for_each(|f| platform::remove_rec(f));
            self.touch();
        }
    }

    /// Pushes everything that changes how the app looks and moves.
    fn apply(&mut self) {
        let idx = |v: &str, all: [&str; 3]| all.iter().position(|a| *a == v).unwrap_or(0) as i32;
        self.ui(|u| {
            u.set_hue(self.num("hue") as f32);
            u.set_mode(idx(&self.pick("mode"), ["Auto", "Light", "Dark"]));
            u.set_layout(idx(&self.pick("layout"), ["Auto", "Phone", "Desktop"]));
            u.set_fs(self.num("fs") as f32 / 100.0);
            u.set_rr(self.num("rr") as f32 / 100.0);
            u.set_bounce((self.num("bounce") / 20.0).round() as i32);
            u.set_speed(self.num("speed") as f32 / 100.0);
            u.set_still(self.on("still"));
            u.set_bold(self.on("bold"));
            u.set_left_handed(self.on("left"));
            u.set_strike(self.on("strike"));
            u.set_ed_unit(self.pick("words").to_lowercase().into());
        });
        if self.set.def("secure").is_some() {
            platform::secure(self.on("secure"));
        }
        self.wake();
    }

    fn draw_sets(&mut self) {
        let f = self.set_find.to_lowercase();
        let base = self.num("hue") as f32;
        let mut out = vec![];
        for s in &self.set.sections {
            let items: Vec<Setting> = s
                .items
                .iter()
                .filter(|d| settings::matches(&format!("{} {} {}", s.name, d.label, d.hint), &f))
                .map(|d| {
                    let v = self.set.get(&self.st, d.key);
                    let mut o = Setting { key: d.key.into(), label: d.label.into(), hint: d.hint.into(), ..Default::default() };
                    match &d.kind {
                        Kind::Toggle(_) => {
                            o.kind = "toggle".into();
                            o.on = v.as_bool().unwrap_or(false);
                        }
                        Kind::Range(_, lo, hi, step, unit) => {
                            o.kind = "range".into();
                            (o.num, o.lo, o.hi, o.step, o.unit) = (v.as_f64().unwrap_or(0.0) as f32, *lo as f32, *hi as f32, *step as f32, (*unit).into());
                        }
                        Kind::Pick(_, all) => {
                            o.kind = "seg".into();
                            o.sel = v.as_str().unwrap_or("").into();
                            o.opts = model(all.iter().map(|&s| SharedString::from(s)).collect());
                        }
                        Kind::Button(b) => {
                            o.kind = "button".into();
                            let set = d.key == "pin" && self.st.settings.contains_key("pin");
                            let sure = self.armed.as_ref().is_some_and(|(k, _)| k == d.key);
                            o.sel = if set { "Remove the PIN" } else if sure { "Press again to confirm" } else { b }.into();
                        }
                        Kind::Dial(_) => o.kind = "dial".into(),
                        Kind::Paste(h) => {
                            o.kind = "paste".into();
                            o.sel = (*h).into();
                        }
                    }
                    o
                })
                .collect();
            if !items.is_empty() {
                out.push((s.name, s.icon, (base + s.tint) % 360.0, !f.is_empty() || self.open_groups.contains(s.name), items));
            }
        }
        let live = out.iter().any(|g| g.3 && g.4.iter().any(|s| s.kind == "dial"));
        self.ui(|u| u.set_dial_live(live));
        // Same groups as before: change them in place so animations and open text boxes carry on
        let same = self.groups.row_count() == out.len()
            && out.iter().enumerate().all(|(i, o)| self.groups.row_data(i).is_some_and(|g| g.name == o.0 && g.items.row_count() == o.4.len()));
        if same {
            for (i, (_, _, hue, open, items)) in out.into_iter().enumerate() {
                let Some(mut g) = self.groups.row_data(i) else { continue };
                for (j, it) in items.into_iter().enumerate() {
                    let old = g.items.row_data(j);
                    if let Some(o) = old {
                        if (o.on, o.num, &o.sel) != (it.on, it.num, &it.sel) || o.key != it.key {
                            let opts = if o.key == it.key { o.opts } else { it.opts.clone() };
                            g.items.set_row_data(j, Setting { opts, ..it });
                        }
                    }
                }
                if g.hue != hue || g.open != open {
                    (g.hue, g.open) = (hue, open);
                    self.groups.set_row_data(i, g);
                }
            }
        } else {
            self.groups.set_vec(out.into_iter().map(|(n, i, hue, open, items)| SetGroup { name: n.into(), icon: i.to_string().into(), hue, open, items: model(items) }).collect::<Vec<_>>());
        }
    }

    fn set_num(&mut self, key: &str, v: f64) {
        if (self.num(key) - v).abs() < 1e-6 {
            return;
        }
        self.put(key, json!(v));
        self.apply();
        self.fx("rat");
        self.draw_sets();
        if key == "fs" {
            self.draw_notes();
        }
    }

    fn dial(&mut self, what: &str, x: f32, y: f32) {
        let ang = x.atan2(-y).to_degrees();
        match what {
            "down" => {
                self.dial = Some((ang, self.num("hue") as f32));
                self.fx("tap");
            }
            "up" => {
                if self.dial.take().is_some() {
                    self.fx("lock");
                    self.recolour();
                }
            }
            "move" => {
                let Some((last, h)) = self.dial else { return };
                let d = (ang - last + 540.0).rem_euclid(360.0) - 180.0;
                let h = h + d;
                self.dial = Some((ang, h));
                let new = h.round().rem_euclid(360.0);
                let old = self.num("hue") as f32;
                if (new / 12.0).floor() != (old / 12.0).floor() && self.on("ratch") {
                    self.fx("rat");
                }
                if new != old {
                    self.put("hue", json!(new));
                    self.ui(|u| u.set_hue(new));
                }
            }
            "scroll" => {
                if (x - self.scroll).abs() > 46.0 {
                    let d = self.scroll - x;
                    self.scroll = x;
                    if self.side.open && self.side.vel == 0.0 {
                        self.shove((d * 3.0).clamp(-300.0, 300.0));
                        if self.on("hscr") && self.on("ratch") {
                            self.click("rat", 0.6);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // ---------- clicks ----------
    fn fx(&mut self, name: &str) {
        self.click(name, 1.0);
    }
    fn click(&mut self, name: &str, level: f32) {
        let ms: &[u64] = match name {
            "rat" | "key" => &[3],
            "page" => &[4],
            "tap" => &[5],
            "nav" => &[6],
            "check" => &[8],
            "lock" => &[14],
            "on" => &[4, 30, 7],
            "off" => &[7, 30, 4],
            "full" => &[6, 40, 6, 40, 10],
            _ => &[],
        };
        if self.on("hap") && !ms.is_empty() && (name != "key" || self.on("hkey")) {
            let k = ["Tiny", "Light", "Firm"].iter().position(|s| *s == self.pick("hstr")).unwrap_or(0);
            let f = [1.0, 1.5, 2.4][k];
            let v: Vec<u64> = ms.iter().enumerate().map(|(i, &m)| if i % 2 == 0 { (m as f64 * f).round() as u64 } else { m }).collect();
            platform::buzz(&v, k as u8);
        }
        let quiet = self.on("quiet") && {
            use chrono::Timelike;
            let h = chrono::Local::now().hour();
            !(7..22).contains(&h)
        };
        // Its own clicks would end up on the tape
        if self.on("snd") && !quiet && !self.rec.on && (name != "key" || self.on("keysnd")) {
            let vol = (self.num("vol") as f32 / 100.0).powf(1.5) * 1.6;
            let kit = self.pick("kit");
            self.audio.click(&kit, name, vol * level);
        }
    }

    // ---------- motion ----------
    /// Gives every turning thing a push.
    fn shove(&mut self, v: f32) {
        if !self.on("still") {
            self.kick_v += v;
            self.wake();
        }
    }
    /// Frames only run while something moves, to spare the battery.
    fn wake(&mut self) {
        let was = self.ui(|u| u.get_running()).unwrap_or(false);
        let want = self.moving();
        if want && !was {
            self.last = Instant::now();
        }
        self.ui(|u| u.set_running(want));
    }
    fn moving(&self) -> bool {
        let target = if self.side.open { TRAVEL } else { 0.0 };
        self.warm > 0 || (self.on("idle") && !self.on("still")) || self.kick_v.abs() > 1.0 || self.side.pos != target || self.rec.on || self.rec.count > 0 || self.playing || self.snack_left > 0.0
    }

    fn frame(&mut self) {
        self.bench_step();
        let dt = self.last.elapsed().as_secs_f32().min(0.05);
        self.last = Instant::now();
        if self.warm > 0 {
            self.warm -= 1;
            // How the screens stand, and how far out the settings are. They swing a little past both ends.
            const POSES: [(i32, f32); WARM as usize] = [(0, 0.0), (2, 0.01), (3, -0.02), (3, 1.04), (3, 0.9), (2, 0.4), (1, 0.0)];
            let (pose, p) = POSES[self.warm as usize];
            self.ui(|u| {
                u.set_warm(pose);
                u.set_side_x(p * TRAVEL);
                u.set_side_p(p);
            });
            if self.warm == 0 {
                platform::drawn();
            }
        }
        let still = self.on("still");
        if self.on("idle") && !still {
            // Whole turns fit into six minutes for every speed used, so wrapping never shows
            self.t = (self.t + dt) % 360.0;
        }
        self.kick = (self.kick + self.kick_v * dt).rem_euclid(1440.0);
        self.kick_v *= (-3.0 * dt).exp();
        if self.kick_v.abs() < 1.0 {
            self.kick_v = 0.0;
        }
        if self.rec.on {
            self.reel = (self.reel - 150.0 * dt).rem_euclid(360.0);
        }
        if self.playing {
            self.reel = (self.reel - 200.0 * dt * self.num("rate") as f32 / 100.0).rem_euclid(360.0);
        }
        self.frame_side(dt, still);
        if self.snack_left > 0.0 {
            self.snack_left -= dt;
            if self.snack_left <= 0.0 {
                self.ui(|u| u.set_snack_up(false));
            }
        }
        self.frame_rec(dt);
        self.frame_play(dt);
        self.ui(|u| {
            u.set_t(self.t);
            u.set_kick(self.kick);
            u.set_reel(self.reel);
        });
        if !self.moving() {
            self.wake();
        }
    }

    fn bench_step(&mut self) {
        if std::env::var_os("MECANOTES_BENCH").is_none() { return }
        const STEPS: [(&str, i32); 13] = [("tab", 1), ("tab", 2), ("tab", 3), ("tab", 0), ("menu", 0), ("menu", 0), ("burger", 0), ("burger", 0), ("tab", 1), ("tab", 2), ("tab", 3), ("tab", 0), ("menu", 0)];
        let at = self.bench.0.elapsed().as_secs_f32();
        let gap = self.last.elapsed().as_secs_f32() * 1000.0;
        self.bench.2.push((at, gap));
        let i = self.bench.1;
        if i < STEPS.len() && at > 3.0 + 1.5 * i as f32 {
            self.bench.1 += 1;
            self.bench.3.push(format!("{at:.2} {:?}", STEPS[i]));
            self.act(STEPS[i].0, STEPS[i].1, "");
        }
        if self.bench.1 == STEPS.len() && at > 24.0 {
            self.bench.1 += 1;
            println!("BENCH steps {:?}", self.bench.3);
            println!("BENCH slow frames (s, ms): {:?}", self.bench.2.iter().filter(|x| x.1 > 25.0).map(|x| format!("{:.2}:{:.0}", x.0, x.1)).collect::<Vec<_>>());
            for (a, b) in [(0.0, 3.0), (3.0, 9.0), (9.0, 15.0), (15.0, 21.0), (21.0, 24.0)] {
                let mut v: Vec<f32> = self.bench.2.iter().filter(|x| x.0 >= a && x.0 < b).map(|x| x.1).collect();
                v.sort_by(f32::total_cmp);
                if v.is_empty() { continue }
                println!("BENCH {a}-{b}s frames {} median {:.1} p95 {:.1} max {:.1} lost>25ms {:.0}ms", v.len(), v[v.len() / 2], v[v.len() * 95 / 100], v[v.len() - 1], v.iter().filter(|x| **x > 25.0).map(|x| x - 16.7).sum::<f32>());
            }
            println!("BENCH done");
        }
    }

    fn frame_side(&mut self, dt: f32, still: bool) {
        let target = if self.side.open { TRAVEL } else { 0.0 };
        if self.side.pos == target && self.side.vel == 0.0 {
            return;
        }
        if still {
            (self.side.pos, self.side.vel) = (target, 0.0);
        } else {
            let damp = 1.0 - 0.35 * self.num("bounce") as f32 / 100.0;
            let w = 9.0 * self.num("speed") as f32 / 100.0;
            let h = dt / 8.0;
            for _ in 0..8 {
                self.side.vel += (w * w * (target - self.side.pos) - 2.0 * damp * w * self.side.vel) * h;
                self.side.pos += self.side.vel * h;
            }
            if (target - self.side.pos).abs() < 0.3 && self.side.vel.abs() < 4.0 {
                (self.side.pos, self.side.vel) = (target, 0.0);
            }
        }
        let k = (self.side.pos / PITCH + 0.5).floor() as i32;
        if k != self.side.tooth {
            self.side.tooth = k;
            if k == if self.side.open { 18 } else { 0 } {
                self.click("lock", 0.8);
            } else if self.on("ratch") && !still && (1..18).contains(&k) {
                self.click("rat", 0.8);
            }
        }
        // Holds back on every tooth and then slips to the next
        let x = if still { self.side.pos } else { self.side.pos - 0.85 * PITCH * (std::f32::consts::TAU * self.side.pos / PITCH).sin() / std::f32::consts::TAU };
        self.ui(|u| {
            u.set_side_x(x);
            u.set_side_p(x / TRAVEL);
        });
    }

    // ---------- drawing ----------
    fn draw_all(&mut self) {
        self.draw_notes();
        self.draw_list();
        self.draw_shared();
        self.draw_sets();
    }
    fn recolour(&mut self) {
        self.draw_all();
        self.draw_editor();
    }

    fn resized(&mut self, w: f32, wide: bool) {
        if (w - self.width).abs() > 1.0 || wide != self.wide {
            (self.width, self.wide) = (w, wide);
            self.draw_notes();
        }
    }

    fn visible_notes(&self) -> Vec<&Note> {
        let f = self.find.to_lowercase();
        let mut v: Vec<&Note> = self
            .st
            .notes
            .iter()
            .filter(|n| n.deleted.is_none())
            .filter(|n| self.filter == 0 || (self.filter == 2) == n.rec.is_some())
            .filter(|n| f.is_empty() || n.title.to_lowercase().contains(&f) || n.body.to_lowercase().contains(&f))
            .collect();
        match self.pick("sort").as_str() {
            "Oldest" => v.sort_by_key(|n| (n.created, n.id)),
            "A to Z" => v.sort_by_key(|n| n.title.to_lowercase()),
            _ => v.sort_by_key(|n| std::cmp::Reverse((n.created, n.id))),
        }
        if self.on("pinf") {
            v.sort_by_key(|n| !n.pinned);
        }
        v
    }

    fn draw_notes(&mut self) {
        let (fs, hue) = (self.num("fs") as f32 / 100.0, self.num("hue") as f32);
        let (prev, dates) = (self.on("prev"), self.on("dates"));
        let ncol = match self.pick("cols").as_str() {
            "One" => 1,
            "Two" => 2,
            _ if self.wide => ((self.width - 20.0) / 220.0).floor().max(1.0) as usize,
            _ => 2,
        };
        let per_line = (((self.width - 32.0) / ncol as f32 - 46.0) / (8.2 * fs)).max(8.0);
        let lines = |s: &str| s.lines().map(|l| (l.chars().count() as f32 / per_line).ceil().max(1.0)).sum::<f32>();
        let mut cols: Vec<(f32, Vec<NoteCard>)> = vec![(0.0, vec![]); ncol];
        let list = self.visible_notes();
        let shown = list.len();
        for n in list {
            let mut body: String = n.body.trim().lines().take(6).collect::<Vec<_>>().join("\n");
            let most = (per_line * 5.0) as usize;
            if body.chars().count() > most {
                body = body.chars().take(most).collect::<String>().trim_end().to_string() + "…";
            }
            let mut when = if dates { day(n.created) } else { String::new() };
            if let Some(r) = &n.rec {
                when = if when.is_empty() { clock(r.secs) } else { format!("{when}, {}", clock(r.secs)) };
            }
            let title = if n.title.trim().is_empty() { "Untitled" } else { n.title.trim() };
            let c = NoteCard {
                id: n.id,
                title: title.into(),
                body: if prev { body.into() } else { SharedString::new() },
                when: when.into(),
                hue: (hue + n.tint) % 360.0,
                pinned: n.pinned,
                voice: n.rec.is_some(),
                wave: n.rec.as_ref().map(|r| model(audio::bars(&r.wave, 20))).unwrap_or_default(),
            };
            let h = 60.0 + lines(&c.title) * 24.0 * fs + if c.voice { 52.0 } else { lines(&c.body) * 20.0 * fs };
            let i = (0..ncol).min_by(|&a, &b| cols[a].0.total_cmp(&cols[b].0)).unwrap_or(0);
            cols[i].0 += h;
            cols[i].1.push(c);
        }
        if self.cols.len() != ncol {
            self.cols = (0..ncol).map(|_| Rc::new(VecModel::default())).collect();
            self.ui(|u| u.set_columns(model(self.cols.iter().map(|c| ModelRc::from(c.clone())).collect())));
        }
        for (m, (_, new)) in self.cols.iter().zip(cols) {
            // Cards that stay put keep their place; only a changed order replays the entrance
            if m.row_count() == new.len() && new.iter().enumerate().all(|(i, c)| m.row_data(i).is_some_and(|o| o.id == c.id)) {
                for (i, c) in new.into_iter().enumerate() {
                    m.set_row_data(i, c);
                }
            } else {
                m.set_vec(new);
            }
        }
        let total = self.st.notes.iter().filter(|n| n.deleted.is_none()).count();
        self.ui(|u| {
            u.set_note_count(total as i32);
            u.set_shown_count(shown as i32);
            u.set_filter(self.filter);
            u.set_searching(self.searching);
        });
    }

    fn draw_list(&mut self) {
        self.st.list = self.st.list.min(self.st.lists.len().saturating_sub(1));
        let (sink, hide) = (self.on("sink"), self.on("hide") && !self.list_edit);
        let l = self.st.lists.get(self.st.list).cloned().unwrap_or_default();
        let mut order: Vec<usize> = (0..l.items.len()).filter(|&i| !(hide && l.items[i].done)).collect();
        if sink && !self.list_edit {
            order.sort_by_key(|&i| l.items[i].done);
        }
        let mut pos = vec![-1; l.items.len()];
        order.iter().enumerate().for_each(|(p, &i)| pos[i] = p as i32);
        let new: Vec<ListRow> = l.items.iter().zip(&pos).map(|(i, &pos)| ListRow { id: i.id, text: i.text.as_str().into(), done: i.done, pos }).collect();
        // Rows are matched by id, so each one slides to its new place instead of blinking there
        let old: Vec<i32> = self.rows.iter().map(|r| r.id).collect();
        if !old.is_empty() && !new.iter().any(|r| old.contains(&r.id)) {
            self.rows.set_vec(vec![]);
        }
        let mut i = 0;
        while i < self.rows.row_count() {
            let id = self.rows.row_data(i).map(|r| r.id);
            if new.iter().any(|r| Some(r.id) == id) { i += 1 } else { self.rows.remove(i); }
        }
        for r in new {
            match self.rows.iter().position(|o| o.id == r.id) {
                Some(i) => {
                    if self.rows.row_data(i).is_some_and(|o| o != r) {
                        self.rows.set_row_data(i, r);
                    }
                }
                None => self.rows.push(r),
            }
        }
        self.ui(|u| {
            u.set_list_names(model(self.st.lists.iter().map(|l| SharedString::from(l.title.as_str())).collect()));
            u.set_list_cur(self.st.list as i32);
            u.set_list_title(l.title.as_str().into());
            u.set_rows_shown(order.len() as i32);
            u.set_done(l.items.iter().filter(|i| i.done).count() as i32);
            u.set_total(l.items.len() as i32);
            u.set_list_edit(self.list_edit);
        });
    }

    fn draw_shared(&mut self) {
        let names = self.on("names");
        let name = |id: &i32| self.st.people.iter().find(|p| p.id == *id).map(|p| p.name.clone());
        let shares: Vec<ShareRow> = self
            .st
            .lists
            .iter()
            .enumerate()
            .filter(|(_, l)| !l.people.is_empty())
            .map(|(i, l)| {
                let how = if l.can_edit { "Can edit" } else { "View only" };
                let who = l.people.iter().filter_map(name).collect::<Vec<_>>().join(", ");
                ShareRow { id: i as i32, title: l.title.as_str().into(), sub: if names { format!("{who}. {how}") } else { how.into() }.into() }
            })
            .collect();
        let people: Vec<UiPerson> = self
            .st
            .people
            .iter()
            .map(|p| {
                let on: Vec<&str> = self.st.lists.iter().filter(|l| l.people.contains(&p.id)).map(|l| l.title.as_str()).collect();
                let kind = if p.family { "Family" } else { "Friend" };
                UiPerson {
                    id: p.id,
                    name: p.name.as_str().into(),
                    initial: p.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default().into(),
                    hue: p.hue,
                    family: p.family,
                    sub: if on.is_empty() { kind.into() } else { format!("{kind}. {}", on.join(", ")).into() },
                    on: self.who.contains(&p.id),
                }
            })
            .collect();
        self.ui(|u| {
            u.set_shares(model(shares));
            u.set_people(model(people));
            u.set_sheet(self.sheet.is_some());
            if let Some(i) = self.sheet {
                u.set_sheet_title(self.st.lists.get(i).map(|l| l.title.as_str()).unwrap_or("").into());
                u.set_sheet_list(i as i32);
            }
            u.set_sheet_edit(self.can_edit);
            u.set_sheet_n(self.who.len() as i32);
        });
    }

    fn draw_editor(&mut self) {
        let Some(n) = self.edit.and_then(|id| self.st.note(id)).cloned() else { return };
        let hue = (self.num("hue") as f32 + n.tint) % 360.0;
        self.ui(|u| {
            u.set_ed_hue(hue);
            u.set_ed_pin(n.pinned);
            u.set_ed_voice(n.rec.is_some());
        });
        self.draw_count();
    }
    fn draw_count(&mut self) {
        let Some(n) = self.edit.and_then(|id| self.st.note(id)) else { return };
        let words = self.pick("words") == "Words";
        let c = if words { n.body.split_whitespace().count() } else { n.body.chars().count() };
        let unit = match (words, c) {
            (true, 1) => "word",
            (true, _) => "words",
            (false, 1) => "letter",
            _ => "letters",
        };
        self.ui(|u| {
            u.set_ed_count(c.to_string().into());
            u.set_ed_unit(unit.into());
        });
    }

    fn snack(&mut self, msg: &str, undo: Option<Undo>) {
        self.snack_left = if undo.is_some() { 5.5 } else { 2.8 };
        self.undo = undo;
        self.ui(|u| {
            u.set_snack(msg.into());
            u.set_snack_above(self.tab == 1);
            u.set_snack_undo(self.undo.is_some());
            u.set_snack_up(true);
        });
        self.wake();
    }

    fn rest(&self) {
        let win = self.win.clone();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            if let Some(w) = win.upgrade() {
                w.invoke_rest();
            }
        });
    }
    fn set_tab(&mut self, t: i32) {
        self.rest();
        if t != 0 && self.searching {
            self.searching = false;
            self.find.clear();
            self.draw_notes();
        }
        self.tab = t;
        self.ui(|u| u.set_tab(t));
    }
    fn set_menu(&mut self, v: bool) {
        self.menu = v;
        self.ui(|u| u.set_menu(v));
    }

    // ---------- editor ----------
    fn open(&mut self, id: i32, from: Option<[f32; 4]>) {
        let Some(n) = self.st.note(id).cloned() else { return };
        self.stop_tape();
        if self.edit != Some(id) {
            self.finish_edit();
        }
        self.edit = Some(id);
        self.st.last_note = Some(id);
        self.touch();
        let r = n.rec.clone().unwrap_or_default();
        let m: Vec<f32> = r.marks.iter().map(|m| (m / r.secs.max(0.1)).clamp(0.0, 1.0)).collect();
        self.ui(|u| {
            if let Some([x, y, w, h]) = from {
                u.set_rx(x);
                u.set_ry(y);
                u.set_rw(w);
                u.set_rh(h);
            }
            u.set_ed_id(id);
            u.set_ed_title(n.title.as_str().into());
            u.set_ed_body(n.body.as_str().into());
            u.set_ed_wave(model(audio::bars(&r.wave, 26)));
            u.set_ed_marks(model(m));
            u.set_ed_prog(0.0);
            u.set_ed_time(clock(r.secs).into());
            u.set_ed_open(true);
            u.set_snack_up(false);
        });
        self.snack_left = 0.0;
        self.draw_editor();
    }

    /// Tidies up the note that was open: names it, or drops it if nothing was ever written.
    fn finish_edit(&mut self) {
        let Some(id) = self.edit.take() else { return };
        self.stop_tape();
        self.tape = None;
        let auto = self.on("auto");
        if let Some(n) = self.st.note_mut(id) {
            if n.title.trim().is_empty() && auto {
                let first = n.body.trim().lines().next().unwrap_or("");
                n.title = first.chars().take(40).collect();
            }
            if n.title.trim().is_empty() && n.body.trim().is_empty() && n.rec.is_none() {
                self.st.notes.retain(|n| n.id != id);
            }
        }
        self.st.last_note = None;
        self.touch();
        self.draw_notes();
    }
    fn close_edit(&mut self) {
        self.finish_edit();
        self.ui(|u| {
            u.set_ed_open(false);
            u.set_ed_id(-1);
        });
        self.rest();
    }

    fn new_note(&mut self) -> i32 {
        let id = self.st.id();
        let tint = if self.on("rtint") { TINTS[id as usize % 4] } else { 0.0 };
        self.st.notes.push(Note { id, tint, created: now(), ..Default::default() });
        self.touch();
        id
    }

    fn edited(&mut self, what: &str, v: &str) {
        match what {
            "find" => {
                self.find = v.into();
                self.draw_notes();
            }
            "sets" => {
                self.set_find = v.into();
                self.draw_sets();
            }
            "backup" => return self.restore(v),
            "list" => {
                let i = self.st.list;
                if let Some(l) = self.st.lists.get_mut(i) {
                    l.title = v.into();
                }
                self.touch();
            }
            "title" | "body" => {
                // Enter on a phone keyboard arrives as text: it means "on to the note"
                let one = v.replace('\n', "");
                let v = if what == "title" && one != v {
                    self.ui(|u| u.set_ed_title(one.as_str().into()));
                    let win = self.win.clone();
                    slint::Timer::single_shot(std::time::Duration::from_millis(1), move || {
                        if let Some(w) = win.upgrade() {
                            w.invoke_body_focus();
                        }
                    });
                    one.as_str()
                } else {
                    v
                };
                if let Some(n) = self.edit.and_then(|id| self.st.note_mut(id)) {
                    if what == "title" { n.title = v.into() } else { n.body = v.into() }
                }
                self.touch();
                self.draw_count();
                if self.wide {
                    self.draw_notes();
                }
                self.shove(110.0);
            }
            _ => {
                if let Some(id) = what.strip_prefix("item:").and_then(|s| s.parse::<i32>().ok()) {
                    let l = self.st.list;
                    if let Some(i) = self.st.lists.get_mut(l).and_then(|l| l.items.iter_mut().find(|i| i.id == id)) {
                        i.text = v.into();
                    }
                    self.touch();
                }
            }
        }
        self.fx("key");
    }

    // ---------- recording ----------
    fn start_rec(&mut self) {
        if !platform::mic_allowed() {
            self.hint("Allow the microphone, then tap again");
            return;
        }
        self.stop_tape();
        self.fx("lock");
        platform::sound_for(Sound::Record);
        let mic = match Mic::open() {
            Ok(m) => m,
            Err(e) => {
                eprintln!("microphone: {e}");
                platform::sound_for(Sound::Clicks);
                self.hint("Can't reach the microphone");
                return;
            }
        };
        let clean = self.on("noise");
        if self.rec.sink.is_none() {
            self.rec.rate = if self.pick("qual") == "Small" { 16_000 } else { mic.rate.min(48_000) };
            self.rec.file = format!("rec-{}-{}.wav", now(), self.st.next_id + 1);
            self.rec.sink = Sink::open(&self.rec.file, self.rec.rate);
            if self.rec.sink.is_none() {
                self.hint("Can't write the recording");
                return;
            }
        }
        self.rec.shaper = Some(Shaper::new(mic.rate, self.rec.rate, clean));
        self.rec.mic = Some(mic);
        (self.rec.open_for, self.rec.heard) = (0.0, 0.0);
        self.rec.on = true;
        if self.set.def("awake").is_none() || self.on("awake") {
            platform::keep_awake(true);
        }
        self.draw_rec();
        self.wake();
    }
    fn pause_rec(&mut self) {
        if self.rec.mic.take().is_some() {
            platform::sound_for(Sound::Clicks);
        }
        self.rec.on = false;
        self.rec.count = 0;
        if let Some(s) = &mut self.rec.sink {
            s.flush();
        }
        platform::keep_awake(false);
        self.draw_rec();
    }
    fn hint(&mut self, s: &str) {
        self.ui(|u| u.set_rec_hint(s.into()));
    }
    fn draw_rec(&mut self) {
        let r = &self.rec;
        let h = if r.on { "Recording. Tap to pause" } else if r.secs > 0.0 { "Paused. Tap to carry on" } else { "Tap to record" };
        self.ui(|u| {
            u.set_rec(r.on);
            u.set_rec_t(r.secs);
            u.set_marks(r.marks.len() as i32);
            u.set_clock(format!("{}.{}", clock(r.secs), (r.secs * 10.0) as u32 % 10).into());
            u.set_rec_hint(h.into());
        });
    }
    fn frame_rec(&mut self, dt: f32) {
        if self.rec.count > 0 {
            self.rec.count_at -= dt;
            if self.rec.count_at <= 0.0 {
                self.rec.count -= 1;
                self.rec.count_at = 0.6;
                if self.rec.count == 0 {
                    self.start_rec();
                } else {
                    self.fx("check");
                    let c = self.rec.count.to_string();
                    self.hint(&c);
                }
            }
        }
        if self.rec.on {
            self.rec.flush_in -= dt;
            if self.rec.flush_in < 0.0 {
                // A crash costs a couple of seconds at most
                self.rec.flush_in = 2.0;
                if let Some(s) = &mut self.rec.sink {
                    s.flush();
                }
            }
            let refused = self.rec.mic.as_ref().is_some_and(|m| m.refused());
            if refused {
                self.pause_rec();
                self.hint("Allow the microphone, then tap again");
                return;
            }
            let mut input = self.rec.mic.as_ref().map(|m| m.take()).unwrap_or_default();
            if std::env::var_os("MECANOTES_SILENT").is_some() {
                // Tests have no microphone: hum instead
                for _ in 0..(48_000.0 * dt) as usize {
                    self.rec.fake += 1.0 / 48_000.0;
                    let f = self.rec.fake;
                    input.push((f * 1400.0).sin() * 0.4 * (f * 2.3).sin().abs());
                }
            }
            let before = self.rec.secs;
            let mut out = vec![];
            if let (false, Some(s)) = (input.is_empty(), &mut self.rec.shaper) {
                for part in input.chunks(2048) {
                    self.rec.level = s.run(part, &mut out);
                    self.rec.peaks.push(self.rec.level);
                    self.rec.heard = self.rec.heard.max(self.rec.level);
                }
                self.rec.secs += out.len() as f32 / self.rec.rate as f32;
                // Peaks pile up on long recordings: halve them now and then
                if self.rec.peaks.len() > 4000 {
                    self.rec.peaks = self.rec.peaks.chunks(2).map(|c| c.iter().fold(0.0f32, |m, &x| m.max(x))).collect();
                }
            }
            if self.rec.sink.as_mut().is_some_and(|s| !s.push(&out)) {
                self.pause_rec();
                self.snack("Out of space. Recording paused", None);
            }
            // A microphone can open fine and still give nothing. Say so instead of recording silence
            let was = self.rec.open_for;
            self.rec.open_for += dt;
            if self.rec.secs == before && was > 2.5 && self.rec.heard == 0.0 {
                self.pause_rec();
                self.hint("The microphone isn't sending anything");
                return;
            }
            if was <= 3.0 && self.rec.open_for > 3.0 && self.rec.heard < 0.0004 {
                self.hint("Recording, but it's silent. Is the microphone blocked?");
            }
            let max = match self.pick("stop").as_str() {
                "10 min" => 600.0,
                "1 hour" => 3600.0,
                _ => f32::MAX,
            };
            if self.rec.secs >= max {
                self.pause_rec();
                self.save_rec();
                return;
            }
            self.ui(|u| {
                u.set_rec_t(self.rec.secs);
                u.set_clock(format!("{}.{}", clock(self.rec.secs), (self.rec.secs * 10.0) as u32 % 10).into());
            });
        }
        self.wave_at += dt;
        if self.wave_at > 0.045 {
            self.wave_at = 0.0;
            let busy = self.rec.on || self.wave.iter().any(|v| v > 0.05);
            if self.tab == 1 && busy {
                let v = if self.rec.on { (self.rec.level * 5.0).sqrt().clamp(0.04, 1.0) } else { 0.04 };
                for i in 1..WAVE_BARS {
                    if let Some(x) = self.wave.row_data(i) {
                        self.wave.set_row_data(i - 1, x);
                    }
                }
                self.wave.set_row_data(WAVE_BARS - 1, v);
            }
        }
    }
    fn save_rec(&mut self) {
        self.pause_rec();
        let r = std::mem::take(&mut self.rec);
        let Some(s) = r.sink else { return };
        if !s.close(&r.file, r.rate) {
            self.draw_rec();
            return self.snack("Couldn't save the recording", None);
        }
        let id = self.new_note();
        let k = self.st.notes.iter().filter(|n| n.rec.is_some()).count() + 1;
        let title = format!("Recording {k}");
        if let Some(n) = self.st.note_mut(id) {
            n.title = title.clone();
            n.rec = Some(Rec { file: r.file, secs: r.secs, wave: audio::bars(&r.peaks, 48), marks: r.marks });
        }
        self.fx("lock");
        self.draw_rec();
        self.draw_notes();
        self.snack(&format!("Saved as {title}"), None);
    }

    // ---------- playback ----------
    fn play(&mut self) {
        let Some(id) = self.edit else { return };
        if self.playing {
            self.paused_at = self.audio.progress().unwrap_or(0.0);
            self.stop_tape_at(self.paused_at);
            self.fx("off");
            return;
        }
        self.fx("lock");
        if let Some((tid, d, rate)) = &self.tape {
            if *tid == id {
                let (d, rate) = (d.clone(), *rate);
                return self.roll(d, rate);
            }
        }
        let Some(file) = self.st.note(id).and_then(|n| n.rec.as_ref()).map(|r| r.file.clone()) else { return };
        let win = self.win.clone();
        platform::load_rec(&file, move |bytes| {
            // On the web this comes back later; everywhere else, right now. Either way, once this tap is dealt with
            let tape = bytes.as_deref().and_then(audio::read_wav);
            slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                let _ = win;
                CURRENT.with(|c| {
                    let Some(app) = c.borrow().clone() else { return };
                    let mut a = app.borrow_mut();
                    if a.edit != Some(id) {
                        return;
                    }
                    match tape {
                        Some((d, rate)) => {
                            let d = if a.on("skip") { audio::skip_silence(&d, rate) } else { d };
                            let d = Arc::new(d);
                            a.tape = Some((id, d.clone(), rate));
                            a.roll(d, rate);
                        }
                        None => a.snack("The recording file is missing", None),
                    }
                });
            });
        });
    }
    fn roll(&mut self, d: Arc<Vec<i16>>, rate: u32) {
        let speed = self.num("rate") / 100.0;
        platform::sound_for(Sound::Tape);
        let ok = self.audio.play(d, rate, self.paused_at, speed);
        if !ok && std::env::var_os("MECANOTES_SILENT").is_none() {
            self.audio.stop();
            return self.snack("Can't reach the speakers", None);
        }
        self.playing = true;
        self.ui(|u| u.set_playing(true));
        self.wake();
    }
    fn stop_tape(&mut self) {
        self.paused_at = 0.0;
        self.stop_tape_at(0.0);
    }
    fn stop_tape_at(&mut self, p: f32) {
        self.audio.stop();
        if self.playing {
            platform::sound_for(Sound::Clicks);
        }
        self.playing = false;
        self.ui(|u| {
            u.set_playing(false);
            u.set_ed_prog(p);
        });
    }
    fn frame_play(&mut self, dt: f32) {
        if !self.playing {
            return;
        }
        self.audio.pretend(dt as f64);
        let secs = self.edit.and_then(|id| self.st.note(id)).and_then(|n| n.rec.as_ref()).map(|r| r.secs).unwrap_or(0.0);
        match self.audio.progress() {
            Some(p) => {
                self.ui(|u| {
                    u.set_ed_prog(p);
                    u.set_ed_time(format!("{} of {}", clock(p * secs), clock(secs)).into());
                });
            }
            None => {
                self.stop_tape();
                self.ui(|u| u.set_ed_time(clock(secs).into()));
                self.fx("off");
            }
        }
    }

    // ---------- PIN ----------
    fn lock(&mut self, setting: bool) {
        self.pin.clear();
        self.pin_first = None;
        self.pin_set = setting;
        self.show_pin(if setting { "Choose four numbers" } else { "Enter your PIN" });
        self.ui(|u| u.set_locked(true));
    }
    fn unlock(&mut self) {
        self.ui(|u| u.set_locked(false));
        self.rest();
    }
    fn show_pin(&mut self, msg: &str) {
        self.ui(|u| {
            u.set_pin_msg(msg.into());
            u.set_pin_n(self.pin.len() as i32);
        });
    }
    fn pin_key(&mut self, k: i32) {
        match k {
            0..=9 if self.pin.len() < 4 => {
                self.pin.push((b'0' + k as u8) as char);
                self.fx("nav");
                self.shove(200.0);
            }
            10 => {
                self.pin.pop();
                self.fx("off");
            }
            // Cancel only means something while choosing a PIN
            11 if self.pin_set => {
                self.fx("off");
                self.unlock();
            }
            11 if cfg!(target_os = "android") => {
                self.leave();
                let _ = slint::quit_event_loop();
            }
            _ => {}
        }
        if self.pin.len() < 4 {
            return self.ui(|u| u.set_pin_n(self.pin.len() as i32)).unwrap_or(());
        }
        let p = std::mem::take(&mut self.pin);
        if self.pin_set {
            match self.pin_first.take() {
                None => {
                    self.pin_first = Some(p);
                    self.show_pin("Once more to check");
                }
                Some(f) if f == p => {
                    self.put("pin", json!(pin_hash(&p)));
                    self.fx("full");
                    self.unlock();
                    self.draw_sets();
                    self.snack("PIN set", None);
                }
                Some(_) => {
                    self.fx("off");
                    self.show_pin("They didn't match. Choose four numbers");
                }
            }
        } else if self.st.settings.get("pin").and_then(Value::as_str) == Some(&pin_hash(&p)) {
            self.fx("lock");
            self.shove(1200.0);
            self.unlock();
        } else {
            self.fx("off");
            self.shove(-700.0);
            self.show_pin("Not that one. Try again");
        }
    }
    fn came_back(&mut self, secs: i64) {
        self.last = Instant::now();
        let after = match self.pick("lockt").as_str() {
            "Now" => 0,
            "5 min" => 300,
            _ => 60,
        };
        if self.st.settings.contains_key("pin") && secs >= after && !self.rec.on {
            self.lock(false);
        }
    }

    // ---------- backup ----------
    fn restore(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let ok = serde_json::from_str::<Value>(text).ok().filter(|v| v.get("notes").is_some_and(Value::is_array)).and_then(|v| serde_json::from_value::<State>(v).ok());
        match ok {
            Some(mut st) => {
                // The PIN stays as it is on this device
                st.settings.remove("pin");
                if let Some(p) = self.st.settings.get("pin") {
                    st.settings.insert("pin".into(), p.clone());
                }
                self.close_edit();
                self.st = st;
                self.touch();
                self.apply();
                self.draw_all();
                self.fx("full");
                self.snack("Backup restored", None);
            }
            None => self.snack("That isn't a Mecanotes backup", None),
        }
    }

    fn copy(&mut self, text: &str, msg: &str) {
        if !platform::copy(text) {
            if let Some(w) = self.win.upgrade() {
                w.invoke_copy(text.into());
            }
        }
        self.snack(msg, None);
    }

    /// True the second time a button that can't be undone is pressed.
    fn sure(&mut self, key: &str) -> bool {
        if self.armed.take().is_some_and(|(k, t)| k == key && t.elapsed().as_secs() < 6) {
            return true;
        }
        self.armed = Some((key.into(), Instant::now()));
        self.fx("on");
        self.draw_sets();
        false
    }

    fn button(&mut self, key: &str) {
        match key {
            "pin" => {
                self.fx("tap");
                if self.st.settings.remove("pin").is_some() {
                    self.touch();
                    self.draw_sets();
                    self.snack("PIN removed", None);
                } else {
                    self.lock(true);
                }
            }
            "restore" => {
                let k = self.st.notes.iter_mut().filter_map(|n| n.deleted.take()).count();
                self.fx("on");
                self.touch();
                self.draw_notes();
                self.snack(&match k {
                    0 => "Nothing in the bin".to_string(),
                    1 => "1 note put back".to_string(),
                    k => format!("{k} notes put back"),
                }, None);
            }
            "empty" => {
                if self.sure(key) {
                    let (gone, keep): (Vec<_>, Vec<_>) = self.st.notes.drain(..).partition(|n| n.deleted.is_some());
                    self.st.notes = keep;
                    gone.iter().filter_map(|n| n.rec.as_ref()).for_each(|r| platform::remove_rec(&r.file));
                    self.undo = None;
                    self.touch();
                    self.fx("lock");
                    self.draw_sets();
                    self.snack("Bin emptied", None);
                }
            }
            "untick" | "clear" => {
                let i = self.st.list;
                let Some(l) = self.st.lists.get_mut(i) else { return };
                let old = l.items.clone();
                if key == "untick" { l.items.iter_mut().for_each(|x| x.done = false) } else { l.items.retain(|x| !x.done) }
                self.touch();
                self.fx("lock");
                self.draw_list();
                self.snack(if key == "untick" { "List unticked" } else { "Ticked items cleared" }, Some(Undo::Items(i, old)));
            }
            "backup" => {
                self.fx("check");
                let mut st = self.st.clone();
                st.settings.remove("pin");
                let t = serde_json::to_string(&st).unwrap_or_default();
                self.copy(&t, "Backup copied. Paste it somewhere safe");
            }
            "defaults" => {
                if self.sure(key) {
                    self.st.settings.retain(|k, _| k == "pin");
                    self.touch();
                    self.apply();
                    self.fx("lock");
                    self.draw_all();
                    self.draw_editor();
                }
            }
            _ => {}
        }
    }

    // ---------- every tap ----------
    fn act(&mut self, name: &str, n: i32, s: &str) {
        match name {
            "tab" => {
                if self.menu {
                    self.set_menu(false);
                }
                if self.ui(|u| u.get_ed_open()).unwrap_or(false) && !self.wide {
                    self.close_edit();
                }
                if s == "find" {
                    self.searching = true;
                    self.set_tab(0);
                    self.draw_notes();
                    return;
                }
                if n == self.tab {
                    self.fx("tap");
                    return self.shove(500.0);
                }
                let d = n - self.tab;
                // A message placed for one screen can be in the way on the next. One with Undo is worth keeping
                if (self.tab == 1 || n == 1) && self.undo.is_none() {
                    self.snack_left = 0.0;
                    self.ui(|u| u.set_snack_up(false));
                }
                self.fx("nav");
                self.set_tab(n);
                self.shove(d as f32 * 260.0);
            }
            "find" => {
                self.fx("tap");
                self.searching = !self.searching;
                self.find.clear();
                self.draw_notes();
                self.shove(300.0);
            }
            "menu" => {
                let v = !self.menu;
                self.set_menu(v);
                self.fx(if v { "on" } else { "off" });
                self.shove(if v { 420.0 } else { -420.0 });
            }
            "burger" => {
                if self.menu {
                    self.set_menu(false);
                }
                self.side.open = !self.side.open;
                self.rest();
                let o = self.side.open;
                self.ui(|u| u.set_side_open(o));
                self.fx("nav");
                self.wake();
            }
            "back" => {
                // Android can report one press both as a key and as a gesture
                if self.last_back.elapsed().as_millis() < 250 {
                    return;
                }
                self.last_back = Instant::now();
                if self.sheet.is_some() {
                    self.act("unsheet", 0, "");
                } else if self.menu {
                    self.act("menu", 0, "");
                } else if self.side.open {
                    self.act("burger", 0, "");
                } else if self.edit.is_some() {
                    self.act("close", 0, "");
                } else if self.searching {
                    self.act("find", 0, "");
                } else if self.list_edit {
                    self.act("editlist", 0, "");
                } else if self.tab != 0 {
                    self.act("tab", 0, "");
                } else if cfg!(target_os = "android") {
                    self.leave();
                    let _ = slint::quit_event_loop();
                }
            }
            "filter" => {
                self.fx("tap");
                self.filter = n;
                self.draw_notes();
                self.shove(300.0);
            }
            "newnote" => {
                self.set_menu(false);
                if self.tab != 0 {
                    self.set_tab(0);
                }
                self.finish_edit();
                let id = self.new_note();
                // Grows out of the add button
                let from = self.win.upgrade().map(|w| {
                    let z = w.window().size().to_logical(w.window().scale_factor());
                    if self.wide { [z.width * 0.6, z.height - 160.0, 200.0, 120.0] } else { [z.width - 112.0, z.height - 204.0, 96.0, 96.0] }
                });
                self.open(id, from);
                self.fx("page");
                // Slint takes the focus away from hidden things, so wait until the editor can be seen
                let win = self.win.clone();
                slint::Timer::single_shot(std::time::Duration::from_millis(140), move || {
                    if let Some(w) = win.upgrade() {
                        if Ui::get(&w).get_ed_id() == id {
                            w.invoke_edit_focus();
                        }
                    }
                });
            }
            "newrec" => {
                self.set_menu(false);
                self.fx("nav");
                self.set_tab(1);
                self.shove(400.0);
            }
            "newlist" => {
                self.set_menu(false);
                let k = self.st.lists.len() + 1;
                self.st.lists.push(List { title: if k == 1 { "My list".into() } else { format!("List {k}") }, can_edit: true, ..Default::default() });
                self.st.list = k - 1;
                self.list_edit = true;
                self.touch();
                self.fx("on");
                self.draw_list();
                self.set_tab(2);
                self.shove(400.0);
            }
            "open" => {
                let v: Vec<f32> = s.split(',').filter_map(|x| x.parse().ok()).collect();
                self.open(n, v.try_into().ok());
                self.fx("page");
                self.shove(200.0);
            }
            "close" => {
                self.fx("tap");
                self.close_edit();
            }
            "pin" => {
                let Some(x) = self.edit.and_then(|id| self.st.note_mut(id)) else { return };
                x.pinned = !x.pinned;
                let p = x.pinned;
                self.touch();
                self.fx(if p { "on" } else { "off" });
                self.shove(400.0);
                self.draw_editor();
                self.draw_notes();
            }
            "tint" => {
                let Some(x) = self.edit.and_then(|id| self.st.note_mut(id)) else { return };
                let i = TINTS.iter().position(|t| *t == x.tint).map_or(0, |i| (i + 1) % 4);
                x.tint = TINTS[i];
                self.touch();
                self.fx("tap");
                self.shove(500.0);
                self.draw_editor();
                self.draw_notes();
            }
            "tolist" => {
                let Some(x) = self.edit.and_then(|id| self.st.note(id)).cloned() else { return };
                let mut lines: Vec<(String, bool)> = x.body.lines().filter_map(parse_item).collect();
                // A list somebody sent starts with its name
                let title = if !x.title.trim().is_empty() {
                    x.title.trim().to_string()
                } else if x.body.contains("[ ]") && !x.body.trim_start().starts_with('[') && !lines.is_empty() {
                    lines.remove(0).0
                } else {
                    "New list".into()
                };
                let items = lines.into_iter().map(|(text, done)| Item { id: self.st.id(), text, done }).collect();
                self.st.lists.push(List { title, items, can_edit: true, ..Default::default() });
                self.st.list = self.st.lists.len() - 1;
                self.touch();
                self.fx("check");
                self.close_edit();
                self.draw_list();
                self.set_tab(2);
                self.shove(500.0);
                self.snack("Made a list from the note", None);
            }
            "sharenote" => {
                let Some(x) = self.edit.and_then(|id| self.st.note(id)).cloned() else { return };
                self.fx("check");
                let t = format!("{}\n{}", x.title, x.body).trim().to_string();
                if platform::has_share() { platform::share(&x.title, &t) } else { self.copy(&t, "Note copied") }
            }
            "del" => {
                let Some(id) = self.edit else { return };
                if let Some(x) = self.st.note_mut(id) {
                    x.deleted = Some(now());
                }
                self.touch();
                self.fx("lock");
                self.close_edit();
                let u = self.on("undo") && self.st.note(id).is_some();
                self.snack("Note deleted", u.then_some(Undo::Note(id)));
            }
            "play" => self.play(),
            "seek" => {
                self.paused_at = n as f32 / 1000.0;
                self.fx("tap");
                if self.playing {
                    if let Some((_, d, r)) = &self.tape {
                        let (d, r) = (d.clone(), *r);
                        self.roll(d, r);
                    }
                } else {
                    self.ui(|u| u.set_ed_prog(self.paused_at));
                }
            }
            "rec" => {
                if self.rec.on || self.rec.count > 0 {
                    self.pause_rec();
                    self.fx("off");
                } else if self.on("count") && self.rec.secs == 0.0 {
                    self.rec.count = 4;
                    self.rec.count_at = 0.0;
                    self.wake();
                } else {
                    self.start_rec();
                }
                self.shove(300.0);
            }
            "mark" => {
                self.rec.marks.push(self.rec.secs);
                self.fx("check");
                self.shove(250.0);
                self.draw_rec();
            }
            "save" => self.save_rec(),
            "list" => {
                self.st.list = n as usize;
                self.list_edit = false;
                self.touch();
                self.fx("tap");
                self.draw_list();
                self.shove(350.0);
            }
            "tick" => {
                let l = self.st.list;
                let Some(l) = self.st.lists.get_mut(l) else { return };
                let Some(i) = l.items.iter_mut().find(|i| i.id == n) else { return };
                i.done = !i.done;
                let (now_on, full) = (i.done, l.items.iter().all(|i| i.done));
                self.touch();
                self.fx(if now_on { "check" } else { "off" });
                self.shove(if now_on { 330.0 } else { -330.0 });
                self.draw_list();
                if full && now_on && self.on("done") {
                    self.fx("full");
                    self.shove(1500.0);
                    self.snack("All done", None);
                }
            }
            "additem" => {
                let Some((text, done)) = parse_item(s) else { return self.fx("off") };
                let id = self.st.id();
                let (l, top) = (self.st.list, self.on("top"));
                if let Some(l) = self.st.lists.get_mut(l) {
                    let at = if top { 0 } else { l.items.len() };
                    l.items.insert(at, Item { id, text, done });
                }
                self.touch();
                self.fx("lock");
                self.shove(400.0);
                self.draw_list();
                self.ui(|u| {
                    u.set_jump_top(top);
                    u.set_jump(id);
                });
            }
            "rmitem" => {
                let i = self.st.list;
                let Some(l) = self.st.lists.get_mut(i) else { return };
                let old = l.items.clone();
                l.items.retain(|i| i.id != n);
                self.touch();
                self.fx("off");
                self.draw_list();
                self.snack("Item removed", Some(Undo::Items(i, old)));
            }
            "editlist" => {
                self.list_edit = !self.list_edit;
                let i = self.st.list;
                if let (false, Some(l)) = (self.list_edit, self.st.lists.get_mut(i)) {
                    l.items.retain(|i| !i.text.trim().is_empty());
                    if l.title.trim().is_empty() {
                        l.title = format!("List {}", i + 1);
                    }
                    self.touch();
                }
                self.fx(if self.list_edit { "on" } else { "off" });
                self.shove(300.0);
                self.draw_list();
                self.draw_shared();
            }
            "rmlist" => {
                let i = self.st.list;
                if i < self.st.lists.len() {
                    let l = self.st.lists.remove(i);
                    self.list_edit = false;
                    self.touch();
                    self.fx("lock");
                    self.draw_list();
                    self.draw_shared();
                    self.snack("List deleted", Some(Undo::List(i, l)));
                }
            }
            "share" | "shlist" => {
                let Some(l) = self.st.lists.get(n as usize) else { return };
                self.who = l.people.clone();
                self.can_edit = if l.people.is_empty() { self.pick("perm") == "Can edit" } else { l.can_edit };
                self.sheet = Some(n as usize);
                self.fx(if name == "share" { "nav" } else { "tap" });
                self.shove(400.0);
                self.draw_shared();
            }
            "unsheet" => {
                self.sheet = None;
                self.rest();
                self.fx("off");
                self.draw_shared();
            }
            "who" => {
                let had = self.who.contains(&n);
                if had { self.who.retain(|w| *w != n) } else { self.who.push(n) }
                self.fx(if had { "off" } else { "on" });
                self.shove(if had { -400.0 } else { 400.0 });
                self.draw_shared();
            }
            "perm" => {
                self.can_edit = n == 0;
                self.fx("tap");
                self.draw_shared();
            }
            "dosh" | "copylist" => {
                let Some(i) = self.sheet.take() else { return };
                let (who, can, ticked) = (self.who.clone(), self.can_edit, self.on("ticks"));
                let Some(l) = self.st.lists.get_mut(i) else { return };
                l.people = who;
                l.can_edit = can;
                let (title, text) = (l.title.clone(), list_text(l, ticked));
                self.touch();
                self.fx("lock");
                self.draw_shared();
                if name == "dosh" && platform::has_share() { platform::share(&title, &text) } else { self.copy(&text, "List copied, ready to paste") }
            }
            "addperson" => {
                let nm = s.trim();
                if nm.is_empty() {
                    return self.fx("off");
                }
                let id = self.st.id();
                self.st.people.push(Person { id, name: nm.into(), family: n == 1, hue: (id as f32 * 137.5) % 360.0 });
                self.touch();
                self.fx("lock");
                self.shove(500.0);
                self.draw_shared();
            }
            "rmperson" => {
                self.st.people.retain(|p| p.id != n);
                self.st.lists.iter_mut().for_each(|l| l.people.retain(|p| *p != n));
                self.touch();
                self.fx("off");
                self.draw_shared();
            }
            "grp" => {
                let o = !self.open_groups.remove(s);
                if o {
                    self.open_groups.insert(s.into());
                }
                self.fx(if o { "on" } else { "off" });
                self.shove(if o { 400.0 } else { -400.0 });
                self.draw_sets();
            }
            "tog" => {
                let v = !self.on(s);
                if !v && s == "snd" {
                    self.fx("off");
                }
                self.put(s, json!(v));
                if s != "snd" || v {
                    self.fx(if v { "on" } else { "off" });
                }
                self.shove(if v { 200.0 } else { -200.0 });
                self.apply();
                if s == "skip" {
                    self.tape = None;
                }
                self.draw_all();
            }
            "btn" => self.button(s),
            "undo" => {
                self.fx("on");
                match self.undo.take() {
                    Some(Undo::Note(id)) => {
                        if let Some(x) = self.st.note_mut(id) {
                            x.deleted = None;
                        }
                    }
                    Some(Undo::List(i, l)) => {
                        let i = i.min(self.st.lists.len());
                        self.st.lists.insert(i, l);
                        self.st.list = i;
                    }
                    Some(Undo::Items(i, v)) => {
                        if let Some(l) = self.st.lists.get_mut(i) {
                            l.items = v;
                        }
                    }
                    None => {}
                }
                self.touch();
                self.snack_left = 0.0;
                self.ui(|u| u.set_snack_up(false));
                self.draw_all();
            }
            "pin-key" => self.pin_key(n),
            _ => {
                if let Some(k) = name.strip_prefix("pick:") {
                    self.put(k, json!(s));
                    self.apply();
                    self.fx("nav");
                    if k == "bin" {
                        self.sweep();
                    }
                    self.draw_all();
                    self.draw_count();
                }
            }
        }
    }
}

fn bench_new() -> bool { std::env::var("MECANOTES_BENCH").map_or(platform::first_draw(), |v| v == "new" || (v == "auto" && platform::first_draw())) }
