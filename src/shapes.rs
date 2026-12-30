//! Path commands for the turning shapes, in a 100 by 100 box.
use std::f32::consts::TAU;
use std::fmt::Write;

/// `lobes` bumps of height `amp`. `sharp` 0 gives a soft cookie; higher values flatten the bumps into gear teeth.
fn poly(lobes: f32, amp: f32, sharp: f32, r: f32) -> String {
    let steps = 240;
    let mut d = String::new();
    for i in 0..=steps {
        let a = i as f32 / steps as f32 * TAU;
        let c = (lobes * a).cos();
        let v = if sharp > 0.0 { (sharp * c).tanh() / sharp.tanh() } else { c };
        let rr = r * (1.0 - amp + amp * v);
        let _ = write!(d, "{}{:.2} {:.2}", if i == 0 { 'M' } else { 'L' }, 50.0 + rr * a.sin(), 50.0 - rr * a.cos());
    }
    d + "Z"
}

fn hole(x: f32, y: f32, r: f32) -> String {
    format!("M{:.2} {y:.2}a{r} {r} 0 1 0 {} 0a{r} {r} 0 1 0 {} 0Z", x - r, 2.0 * r, -2.0 * r)
}

pub fn cookie(lobes: u8) -> String {
    match lobes {
        4 => poly(4.0, 0.14, 0.0, 48.0),
        6 => poly(6.0, 0.075, 0.0, 48.0),
        9 => poly(9.0, 0.065, 0.0, 48.0),
        _ => poly(12.0, 0.05, 0.0, 48.0),
    }
}

pub fn gear(teeth: u8) -> String {
    match teeth {
        8 => poly(8.0, 0.13, 2.6, 48.0) + &hole(50.0, 50.0, 13.0),
        12 => poly(12.0, 0.1, 2.6, 48.0) + &hole(50.0, 50.0, 12.0),
        _ => poly(18.0, 0.065, 2.4, 48.0),
    }
}

pub fn cog() -> String {
    poly(12.0, 0.075, 2.4, 50.0)
}

pub fn hub() -> String {
    let mut d = poly(6.0, 0.15, 4.0, 48.0) + &hole(50.0, 50.0, 11.0);
    for i in 0..3 {
        let a = i as f32 * TAU / 3.0;
        d += &hole(50.0 + 22.0 * a.sin(), 50.0 - 22.0 * a.cos(), 7.5);
    }
    d
}

/// A strip of teeth `width` long, with a tooth every `pitch`, lined up with the middle of the cog at `start`.
pub fn rack(width: f32, pitch: f32, start: f32) -> String {
    let mut d = String::from("M0 15L0 9");
    let mut x = (start / pitch).fract() * pitch - pitch * 1.5;
    while x < width {
        for (at, y) in [(0.18, 9.0), (0.34, 1.0), (0.66, 1.0), (0.82, 9.0)] {
            let _ = write!(d, "L{:.2} {y}", (x + at * pitch).clamp(0.0, width));
        }
        x += pitch;
    }
    let _ = write!(d, "L{width} 9L{width} 15Z");
    d
}
