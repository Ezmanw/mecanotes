//! What gets saved: notes, lists, people and settings.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const TINTS: [f32; 4] = [0.0, 80.0, 200.0, 290.0];

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Rec {
    pub file: String,
    pub secs: f32,
    pub wave: Vec<f32>,
    pub marks: Vec<f32>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Note {
    pub id: i32,
    pub title: String,
    pub body: String,
    /// Degrees away from the app colour
    pub tint: f32,
    pub pinned: bool,
    pub created: i64,
    pub deleted: Option<i64>,
    pub rec: Option<Rec>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Item {
    pub id: i32,
    pub text: String,
    pub done: bool,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct List {
    pub title: String,
    pub items: Vec<Item>,
    pub people: Vec<i32>,
    pub can_edit: bool,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Person {
    pub id: i32,
    pub name: String,
    pub family: bool,
    pub hue: f32,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct State {
    pub notes: Vec<Note>,
    pub lists: Vec<List>,
    pub people: Vec<Person>,
    pub settings: BTreeMap<String, Value>,
    pub next_id: i32,
    pub list: usize,
    pub last_note: Option<i32>,
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

impl State {
    pub fn id(&mut self) -> i32 {
        self.next_id += 1;
        self.next_id
    }
    pub fn note(&self, id: i32) -> Option<&Note> {
        self.notes.iter().find(|n| n.id == id)
    }
    pub fn note_mut(&mut self, id: i32) -> Option<&mut Note> {
        self.notes.iter_mut().find(|n| n.id == id)
    }
    /// Drops deleted notes that are past their time. Returns the recordings to remove.
    pub fn sweep(&mut self, days: Option<i64>) -> Vec<String> {
        let Some(days) = days else { return vec![] };
        let cut = now() - days * 86_400;
        let (gone, keep): (Vec<_>, Vec<_>) = self.notes.drain(..).partition(|n| n.deleted.is_some_and(|d| d <= cut));
        self.notes = keep;
        gone.into_iter().filter_map(|n| n.rec).map(|r| r.file).collect()
    }
}

/// "[x] milk" and "- milk" both become list items; anything else is taken as it is.
pub fn parse_item(line: &str) -> Option<(String, bool)> {
    let s = line.trim();
    let s = s.strip_prefix(['-', '*', '•']).map(str::trim_start).unwrap_or(s);
    let (s, done) = if let Some(r) = s.strip_prefix("[x]").or_else(|| s.strip_prefix("[X]")) {
        (r, true)
    } else if let Some(r) = s.strip_prefix("[ ]").or_else(|| s.strip_prefix("[]")) {
        (r, false)
    } else {
        (s, false)
    };
    let s = s.trim();
    (!s.is_empty()).then(|| (s.to_string(), done))
}

pub fn list_text(l: &List, ticked: bool) -> String {
    let mut out = l.title.clone();
    for i in l.items.iter().filter(|i| ticked || !i.done) {
        out += if i.done { "\n[x] " } else { "\n[ ] " };
        out += &i.text;
    }
    out
}

pub fn clock(secs: f32) -> String {
    let s = secs.max(0.0) as u32;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

pub fn day(ts: i64) -> String {
    use chrono::{Datelike, Local, TimeZone};
    let Some(d) = Local.timestamp_opt(ts, 0).single() else { return String::new() };
    let today = Local::now().date_naive();
    match (today - d.date_naive()).num_days() {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        2..=6 => d.format("%A").to_string(),
        _ if d.year() == today.year() => d.format("%-d %b").to_string(),
        _ => d.format("%-d %b %Y").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_survives_being_shared_as_text() {
        let item = |t: &str, d| Item { id: 0, text: t.into(), done: d };
        let l = List { title: "Shop".into(), items: vec![item("Oats", true), item("Eggs", false)], ..Default::default() };
        let t = list_text(&l, true);
        assert_eq!(t, "Shop\n[x] Oats\n[ ] Eggs");
        let back: Vec<_> = t.lines().skip(1).filter_map(parse_item).collect();
        assert_eq!(back, [("Oats".to_string(), true), ("Eggs".to_string(), false)]);
        assert_eq!(list_text(&l, false), "Shop\n[ ] Eggs");
    }

    #[test]
    fn items_from_loose_text() {
        assert_eq!(parse_item("- milk"), Some(("milk".into(), false)));
        assert_eq!(parse_item("  * [X] tea "), Some(("tea".into(), true)));
        assert_eq!(parse_item("   "), None);
        assert_eq!(parse_item("-"), None);
    }

    #[test]
    fn bin_only_drops_old_deleted_notes() {
        let n = |id, d: Option<i64>| Note { id, deleted: d.map(|d| now() - d * 86_400), rec: Some(Rec { file: format!("{id}"), ..Default::default() }), ..Default::default() };
        let mut s = State { notes: vec![n(1, None), n(2, Some(3)), n(3, Some(40))], ..Default::default() };
        assert!(s.sweep(None).is_empty());
        assert_eq!(s.sweep(Some(30)), ["3"]);
        assert_eq!(s.notes.iter().map(|n| n.id).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn old_saves_still_load() {
        let s: State = serde_json::from_str(r#"{"notes":[{"id":4,"title":"Hi"}],"something_new":1}"#).unwrap();
        assert_eq!(s.notes[0].title, "Hi");
    }

    #[test]
    fn clocks() {
        assert_eq!(clock(62.9), "1:02");
        assert_eq!(clock(3725.0), "1:02:05");
    }
}
