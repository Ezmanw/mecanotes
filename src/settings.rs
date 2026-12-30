//! Every setting, in the order the sidebar shows them.
use crate::model::State;
use serde_json::{Value, json};

pub enum Kind {
    Toggle(bool),
    /// default, lowest, highest, step, unit
    Range(f64, f64, f64, f64, &'static str),
    /// default, choices
    Pick(&'static str, &'static [&'static str]),
    /// what the button says
    Button(&'static str),
    Dial(f64),
    /// hint inside the box
    Paste(&'static str),
}
use Kind::*;

pub struct Def {
    pub key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub kind: Kind,
}

pub struct Section {
    pub name: &'static str,
    pub icon: char,
    pub tint: f32,
    pub items: Vec<Def>,
}

const ANDROID: bool = cfg!(target_os = "android");
const PHONE: bool = cfg!(any(target_os = "android", target_os = "ios"));
const BUZZES: bool = cfg!(any(target_os = "android", target_os = "ios", target_arch = "wasm32"));

fn d(key: &'static str, label: &'static str, hint: &'static str, kind: Kind) -> Def {
    Def { key, label, hint, kind }
}

pub fn all() -> Vec<Section> {
    let s = |name, icon, tint, items: Vec<Option<Def>>| Section { name, icon, tint, items: items.into_iter().flatten().collect() };
    let on = |yes: bool, d: Def| yes.then_some(d);
    let mut v = vec![
        s("Look", '\u{e40a}', 0.0, vec![
            Some(d("hue", "Colour", "Turn the dial", Dial(14.0))),
            Some(d("mode", "Theme", "", Pick("Auto", &["Auto", "Light", "Dark"]))),
            on(!ANDROID, d("layout", "Layout", "Auto changes with the window width", Pick("Auto", &["Auto", "Phone", "Desktop"]))),
            Some(d("fs", "Text size", "", Range(100.0, 85.0, 130.0, 5.0, "%"))),
            Some(d("bold", "Heavier text", "", Toggle(false))),
            Some(d("rr", "Corner roundness", "", Range(100.0, 20.0, 140.0, 10.0, "%"))),
            Some(d("cols", "Note cards", "Columns", Pick("Auto", &["Auto", "One", "Two"]))),
            Some(d("prev", "Show note previews", "", Toggle(true))),
            Some(d("dates", "Show dates on cards", "", Toggle(true))),
        ]),
        s("Motion", '\u{e71c}', 80.0, vec![
            Some(d("bounce", "Bounciness", "", Range(40.0, 0.0, 100.0, 20.0, "%"))),
            Some(d("speed", "Speed", "", Range(100.0, 50.0, 200.0, 10.0, "%"))),
            Some(d("idle", "Always-spinning shapes", "Off: they only turn when you touch things", Toggle(true))),
            Some(d("still", "Reduce motion", "No slides, springs or spinning", Toggle(false))),
        ]),
        s("Sound", '\u{e050}', 250.0, vec![
            Some(d("snd", "Interface sounds", "", Toggle(true))),
            Some(d("vol", "Volume", "", Range(60.0, 0.0, 100.0, 5.0, "%"))),
            Some(d("kit", "Sound set", "", Pick("Wood", &["Wood", "Metal", "Soft"]))),
            Some(d("keysnd", "Clicks while typing", "", Toggle(true))),
            Some(d("ratch", "Cog and dial ratchet", "", Toggle(true))),
            Some(d("quiet", "Quiet hours", "Silent from 22:00 to 07:00", Toggle(false))),
        ]),
        s("Haptics", '\u{e913}', 160.0, vec![
            Some(d("hap", "Haptics", if BUZZES { "" } else { "For devices that can buzz" }, Toggle(true))),
            Some(d("hstr", "Strength", "", Pick("Tiny", &["Tiny", "Light", "Firm"]))),
            Some(d("hkey", "Buzz while typing", "", Toggle(false))),
            Some(d("hscr", "Ticks while scrolling settings", "", Toggle(true))),
        ]),
        s("Notes", '\u{f1fc}', 290.0, vec![
            Some(d("sort", "Sort by", "", Pick("Newest", &["Newest", "Oldest", "A to Z"]))),
            Some(d("pinf", "Keep pinned at the top", "", Toggle(true))),
            Some(d("auto", "Title from first line", "When you leave the title empty", Toggle(true))),
            Some(d("words", "Count", "", Pick("Words", &["Words", "Letters"]))),
            Some(d("rtint", "New colour for each note", "", Toggle(true))),
            Some(d("bin", "Keep deleted notes", "", Pick("30 days", &["7 days", "30 days", "Forever"]))),
            Some(d("restore", "Deleted notes", "Puts all of them back", Button("Restore"))),
            Some(d("empty", "Empty the bin", "They can't come back after this", Button("Empty now"))),
        ]),
        s("Recording", '\u{e31d}', 20.0, vec![
            Some(d("qual", "Quality", "Small suits speech", Pick("High", &["Small", "High"]))),
            Some(d("noise", "Reduce background noise", "", Toggle(true))),
            Some(d("skip", "Skip silence on playback", "", Toggle(false))),
            Some(d("rate", "Playback speed", "The pitch moves too, like tape", Range(100.0, 50.0, 200.0, 25.0, "%"))),
            Some(d("stop", "Stop after", "", Pick("Never", &["10 min", "1 hour", "Never"]))),
            Some(d("count", "Three-click countdown", "Clicks three times, then records", Toggle(false))),
            on(PHONE, d("awake", "Keep screen on", "While recording", Toggle(true))),
        ]),
        s("Lists", '\u{e6b1}', 130.0, vec![
            Some(d("sink", "Move ticked items down", "", Toggle(true))),
            Some(d("hide", "Hide ticked items", "", Toggle(false))),
            Some(d("strike", "Cross out ticked items", "", Toggle(true))),
            Some(d("top", "Add new items at the top", "", Toggle(false))),
            Some(d("done", "Spin when a list is finished", "", Toggle(true))),
            Some(d("untick", "Untick everything", "In the open list", Button("Untick all"))),
            Some(d("clear", "Clear ticked items", "In the open list", Button("Clear ticked"))),
        ]),
        s("Sharing", '\u{ea21}', 210.0, vec![
            Some(d("perm", "New shares start as", "", Pick("Can edit", &["Can edit", "View only"]))),
            Some(d("ticks", "Send ticked items too", "", Toggle(true))),
            Some(d("names", "Show who has each list", "", Toggle(true))),
        ]),
        s("Privacy", '\u{e899}', 320.0, vec![
            Some(d("pin", "PIN lock", "Asks when the app opens. It hides your notes but doesn't encrypt them", Button("Set a PIN"))),
            on(PHONE, d("lockt", "Lock after", "Once you leave the app", Pick("1 min", &["Now", "1 min", "5 min"]))),
            on(ANDROID, d("secure", "Hide from screenshots", "Also blanks the recent apps view", Toggle(false))),
        ]),
        s("Handy extras", '\u{ea0b}', 60.0, vec![
            Some(d("start", "Open on", "", Pick("Notes", &["Notes", "Record", "Lists", "Shared"]))),
            Some(d("resume", "Reopen the last note", "", Toggle(false))),
            Some(d("left", "Left-handed add button", "", Toggle(false))),
            Some(d("undo", "Offer undo after deleting", "", Toggle(true))),
        ]),
        s("Backup", '\u{e161}', 180.0, vec![
            Some(d("backup", "Copy a backup", "Notes, lists and settings as text. Recordings are not in it", Button("Copy backup"))),
            Some(d("import", "Restore a backup", "It replaces what is here now", Paste("Paste the backup here"))),
            Some(d("defaults", "Settings", "Your notes stay as they are", Button("Back to defaults"))),
        ]),
    ];
    v.retain(|s| !s.items.is_empty());
    v
}

/// Every word typed has to start a word of the text, so "pin" doesn't find "spinning".
pub fn matches(text: &str, find: &str) -> bool {
    let (text, find) = (text.to_lowercase(), find.to_lowercase());
    let words: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).collect();
    find.split_whitespace().all(|f| words.iter().any(|w| w.starts_with(f)))
}

pub struct Settings {
    pub sections: Vec<Section>,
}

impl Settings {
    pub fn def(&self, key: &str) -> Option<&Def> {
        self.sections.iter().flat_map(|s| &s.items).find(|d| d.key == key)
    }
    /// The saved value, or the default when nothing sensible is saved.
    pub fn get(&self, st: &State, key: &str) -> Value {
        let saved = st.settings.get(key);
        match self.def(key).map(|d| &d.kind) {
            Some(Toggle(x)) => json!(saved.and_then(Value::as_bool).unwrap_or(*x)),
            Some(Range(x, lo, hi, ..)) => json!(saved.and_then(Value::as_f64).unwrap_or(*x).clamp(*lo, *hi)),
            Some(Dial(x)) => json!(saved.and_then(Value::as_f64).unwrap_or(*x).rem_euclid(360.0)),
            Some(Pick(x, all)) => json!(saved.and_then(Value::as_str).filter(|s| all.contains(s)).unwrap_or(x)),
            _ => Value::Null,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_unique_and_defaults_are_valid() {
        let s = Settings { sections: all() };
        let mut seen = std::collections::HashSet::new();
        for d in s.sections.iter().flat_map(|s| &s.items) {
            assert!(seen.insert(d.key), "{} twice", d.key);
            if let Pick(x, all) = &d.kind {
                assert!(all.contains(x), "{}", d.key);
            }
        }
    }

    #[test]
    fn search_matches_word_starts() {
        assert!(matches("Privacy PIN lock", "pin"));
        assert!(matches("Privacy PIN lock", "lo pr"));
        assert!(!matches("Always-spinning shapes", "pin"));
        assert!(matches("Anything", ""));
    }

    #[test]
    fn nonsense_falls_back() {
        let s = Settings { sections: all() };
        let mut st = State::default();
        st.settings.insert("kit".into(), json!("Kazoo"));
        st.settings.insert("fs".into(), json!(9000));
        assert_eq!(s.get(&st, "kit"), "Wood");
        assert_eq!(s.get(&st, "fs"), 130.0);
    }
}
