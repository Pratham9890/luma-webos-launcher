//! Partial redraw: which part of the logical 1920×1080 scene changed since an earlier frame.
//! Consecutive scenes are compared command by command; a back buffer that still holds the frame
//! `age` presents ago needs the union of the last `age` changes redrawn.
use crate::{renderer::Draw, state::Rect};
use std::{collections::VecDeque, sync::Arc};

/// EGL swap chains rotate a few buffers; older contents are redrawn in full.
const HISTORY: usize = 4;
/// Commands searched ahead to realign after an inserted or removed command (e.g. a focus ring).
const LOOKAHEAD: usize = 8;

/// The redraw region of one frame: `None` is the whole scene, an empty rect is no change.
pub type Damage = Option<Rect>;

const EMPTY: Rect = Rect::new(0., 0., 0., 0.);

#[derive(Default)]
pub struct Tracker {
    previous: Vec<Draw>,
    history: VecDeque<Damage>,
}

impl Tracker {
    /// Records the scene about to be drawn.
    #[cfg(test)]
    pub fn push(&mut self, commands: &[Draw]) {
        self.compare(commands, 2.);
        self.remember(commands.to_vec());
    }

    /// Compares a new scene with the last scene actually presented.
    pub fn compare(&mut self, commands: &[Draw], clip_padding: f32) {
        let damage = if self.previous.is_empty() {
            None
        } else {
            let estimated = diff(&self.previous, commands);
            if estimated.is_some_and(|r| r.w * r.h < 1920. * 1080. / 2.) {
                estimated
            } else {
                let visible = changed_span(&self.previous, commands, clip_padding);
                Some(estimated.map_or(visible, |r| intersection(r, visible)))
            }
        };
        self.history.push_front(damage);
        self.history.truncate(HISTORY);
    }

    /// Takes ownership after the renderer has finished using this scene.
    pub fn remember(&mut self, commands: Vec<Draw>) {
        self.previous = commands;
    }

    pub fn previous(&self) -> &[Draw] {
        &self.previous
    }

    /// What to redraw into a back buffer holding the frame `age` presents ago; 0 means unknown.
    pub fn damage(&self, age: u32) -> Damage {
        let age = age as usize;
        if age == 0 || age > self.history.len() {
            return None;
        }
        self.history
            .iter()
            .take(age)
            .try_fold(EMPTY, |area, damage| Some(union(area, (*damage)?)))
    }

    /// After anything drew into the window outside this tracker, e.g. a resized drawable.
    pub fn reset(&mut self) {
        self.previous.clear();
        self.history.clear();
    }
}

#[derive(Default, Clone, Copy)]
struct PaintState {
    clip: Option<Rect>,
    fade: Option<[f32; 4]>,
    round: Option<(Rect, f32)>,
}

impl PaintState {
    fn advance(&mut self, command: &Draw) {
        match command {
            Draw::Clip(clip) => self.clip = *clip,
            Draw::EdgeFade(fade) => self.fade = *fade,
            Draw::RoundClip(round) => self.round = *round,
            _ => {}
        }
    }

    fn accumulate(&mut self, area: &mut Rect, command: &Draw, padding: f32) {
        self.advance(command);
        if let Some(bounds) = bounds(command) {
            *area = union(
                *area,
                self.clip
                    .map_or(bounds, |clip| intersection(bounds, clip.inset(-padding))),
            );
        }
    }

    fn matches(&self, other: &Self) -> bool {
        same(&Draw::Clip(self.clip), &Draw::Clip(other.clip))
            && self.fade == other.fade
            && match (self.round, other.round) {
                (None, None) => true,
                (Some((r1, a1)), Some((r2, a2))) => same_rect(r1, r2) && a1 == a2,
                _ => false,
            }
    }
}

fn same_rect(a: Rect, b: Rect) -> bool {
    a.x == b.x && a.y == b.y && a.w == b.w && a.h == b.h
}

fn intersection(a: Rect, b: Rect) -> Rect {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    Rect::new(
        x,
        y,
        ((a.x + a.w).min(b.x + b.w) - x).max(0.),
        ((a.y + a.h).min(b.y + b.h) - y).max(0.),
    )
}

/// Bound the differing span in both scenes by the scissors actually used to paint it.
/// An identical suffix can still differ visually until its inherited paint state agrees.
fn changed_span(old: &[Draw], new: &[Draw], padding: f32) -> Rect {
    let prefix = old.iter().zip(new).take_while(|(a, b)| same(a, b)).count();
    let mut before = PaintState::default();
    for command in &old[..prefix] {
        before.advance(command);
    }
    let (old, new) = (&old[prefix..], &new[prefix..]);
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(|(a, b)| same(a, b))
        .count();
    let (old, tail) = old.split_at(old.len() - suffix);
    let mut after = before;
    let mut area = EMPTY;
    for command in old {
        before.accumulate(&mut area, command, padding);
    }
    for command in &new[..new.len() - suffix] {
        after.accumulate(&mut area, command, padding);
    }
    for command in tail {
        if before.matches(&after) {
            break;
        }
        before.accumulate(&mut area, command, padding);
        after.accumulate(&mut area, command, padding);
    }
    area
}

fn diff(old: &[Draw], new: &[Draw]) -> Damage {
    let mut area = EMPTY;
    let mut j = 0;
    for (index, command) in new.iter().enumerate() {
        if j < old.len() && same(&old[j], command) {
            j += 1;
            continue;
        }
        // An inserted command leaves the old one in place; a removed one is skipped over.
        let found = (j..old.len().min(j + LOOKAHEAD)).find(|&k| same(&old[k], command));
        if let Some(k) = found {
            for removed in &old[j..k] {
                area = union(area, bounds(removed)?);
            }
            j = k + 1;
        } else {
            area = union(area, bounds(command)?);
            // During an animation, the same command often changes position every frame.
            // Consume its old position too, or all following commands lose alignment.
            if let Some(previous) = old.get(j)
                && !new[index + 1..new.len().min(index + 1 + LOOKAHEAD)]
                    .iter()
                    .any(|upcoming| same(previous, upcoming))
            {
                area = union(area, bounds(previous)?);
                j += 1;
            }
        }
    }
    for removed in &old[j.min(old.len())..] {
        area = union(area, bounds(removed)?);
    }
    Some(area)
}

/// The area a command can paint. `None` for state that affects everything drawn after it.
pub fn bounds(command: &Draw) -> Option<Rect> {
    match command {
        Draw::Shape(rect, ..)
        | Draw::RoundedGradient(rect, ..)
        | Draw::DiagonalGradient(rect, ..)
        | Draw::HGradient(rect, ..)
        | Draw::DiagonalGradientBorder(rect, ..)
        | Draw::Sheen(rect, ..)
        | Draw::Image(_, rect, ..)
        | Draw::TintedImage(_, rect, ..)
        | Draw::AppImage(_, rect, ..) => Some(rect.inset(-1.)),
        Draw::Shadow(rect, _, blur, _) => Some(rect.inset(-blur - 1.)),
        // Glyphs may extend past their layout box: redraw the full width of the line.
        Draw::Text(_, rect, style, ..) => Some(Rect::new(
            0.,
            rect.y - style.size,
            1920.,
            rect.h + 2. * style.size,
        )),
        Draw::Clip(_) | Draw::RoundClip(_) | Draw::EdgeFade(_) => None,
    }
}

fn same(a: &Draw, b: &Draw) -> bool {
    match (a, b) {
        (Draw::Shape(r1, a1, b1, c1), Draw::Shape(r2, a2, b2, c2)) => {
            same_rect(*r1, *r2) && a1 == a2 && b1 == b2 && c1 == c2
        }
        (Draw::RoundedGradient(r1, a1, t1, b1), Draw::RoundedGradient(r2, a2, t2, b2)) => {
            same_rect(*r1, *r2) && a1 == a2 && t1 == t2 && b1 == b2
        }
        (Draw::DiagonalGradient(r1, a1, t1, b1), Draw::DiagonalGradient(r2, a2, t2, b2)) => {
            same_rect(*r1, *r2) && a1 == a2 && t1 == t2 && b1 == b2
        }
        (Draw::HGradient(r1, a1, t1, b1), Draw::HGradient(r2, a2, t2, b2)) => {
            same_rect(*r1, *r2) && a1 == a2 && t1 == t2 && b1 == b2
        }
        (
            Draw::DiagonalGradientBorder(r1, a1, b1, c1, d1),
            Draw::DiagonalGradientBorder(r2, a2, b2, c2, d2),
        ) => same_rect(*r1, *r2) && a1 == a2 && b1 == b2 && c1 == c2 && d1 == d2,
        (Draw::Shadow(r1, a1, b1, c1), Draw::Shadow(r2, a2, b2, c2)) => {
            same_rect(*r1, *r2) && a1 == a2 && b1 == b2 && c1 == c2
        }
        (Draw::Sheen(r1, a1, p1, c1), Draw::Sheen(r2, a2, p2, c2)) => {
            same_rect(*r1, *r2) && a1 == a2 && p1 == p2 && c1 == c2
        }
        (Draw::Text(t1, r1, s1, c1, x1), Draw::Text(t2, r2, s2, c2, x2)) => {
            t1 == t2 && same_rect(*r1, *r2) && s1 == s2 && c1 == c2 && x1 == x2
        }
        (Draw::Image(p1, r1, a1, c1), Draw::Image(p2, r2, a2, c2)) => {
            p1 == p2 && same_rect(*r1, *r2) && a1 == a2 && c1 == c2
        }
        (Draw::TintedImage(p1, r1, a1, c1, t1), Draw::TintedImage(p2, r2, a2, c2, t2)) => {
            p1 == p2 && same_rect(*r1, *r2) && a1 == a2 && c1 == c2 && t1 == t2
        }
        (Draw::AppImage(i1, r1, c1), Draw::AppImage(i2, r2, c2)) => {
            Arc::ptr_eq(i1, i2) && same_rect(*r1, *r2) && c1 == c2
        }
        (Draw::Clip(c1), Draw::Clip(c2)) => match (c1, c2) {
            (Some(r1), Some(r2)) => same_rect(*r1, *r2),
            (None, None) => true,
            _ => false,
        },
        (Draw::RoundClip(c1), Draw::RoundClip(c2)) => match (c1, c2) {
            (Some((r1, a1)), Some((r2, a2))) => same_rect(*r1, *r2) && a1 == a2,
            (None, None) => true,
            _ => false,
        },
        (Draw::EdgeFade(f1), Draw::EdgeFade(f2)) => f1 == f2,
        _ => false,
    }
}

pub fn intersects(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

fn union(a: Rect, b: Rect) -> Rect {
    if a.w <= 0. || a.h <= 0. {
        return b;
    }
    if b.w <= 0. || b.h <= 0. {
        return a;
    }
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    Rect::new(
        x,
        y,
        (a.x + a.w).max(b.x + b.w) - x,
        (a.y + a.h).max(b.y + b.h) - y,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::TextStyle;

    fn shape(x: f32) -> Draw {
        Draw::Shape(Rect::new(x, 300., 100., 100.), 8., 0., [1., 1., 1., 1.])
    }

    fn wallpaper(path: &str) -> Draw {
        Draw::Image(path.into(), Rect::new(0., 0., 1920., 1080.), 0., false)
    }

    #[test]
    fn unchanged_scene_is_empty_damage() {
        let mut tracker = Tracker::default();
        tracker.push(&[wallpaper("wallpapers/dunes.jpg"), shape(100.)]);
        tracker.push(&[wallpaper("wallpapers/dunes.jpg"), shape(100.)]);
        let damage = tracker.damage(1).unwrap();
        assert_eq!(damage.w * damage.h, 0.);
        let pixels = crate::renderer::Renderer::damage_pixels(damage, 1920, 1080);
        assert_eq!(pixels[2..], [1, 1]);
    }

    #[test]
    fn changed_shape_redraws_both_positions() {
        let mut tracker = Tracker::default();
        tracker.push(&[wallpaper("wallpapers/dunes.jpg"), shape(100.)]);
        tracker.push(&[wallpaper("wallpapers/dunes.jpg"), shape(140.)]);
        let damage = tracker.damage(1).unwrap();
        assert!(damage.x <= 99. && damage.x + damage.w >= 241.);
        assert!(damage.y <= 299. && damage.y + damage.h >= 401.);
        assert!(damage.w < 1920.);
    }

    #[test]
    fn history_unions_changes_since_the_back_buffer_was_last_presented() {
        let mut tracker = Tracker::default();
        tracker.push(&[wallpaper("wallpapers/dunes.jpg"), shape(100.)]);
        tracker.push(&[wallpaper("wallpapers/dunes.jpg"), shape(140.)]);
        tracker.push(&[wallpaper("wallpapers/dunes.jpg"), shape(140.)]);
        let one = tracker.damage(1).unwrap();
        assert_eq!(one.w * one.h, 0.);
        let two = tracker.damage(2).unwrap();
        assert!(two.x <= 99. && two.x + two.w >= 241.);
        assert!(tracker.damage(0).is_none());
    }

    #[test]
    fn inserted_command_realigns_with_lookahead() {
        let mut tracker = Tracker::default();
        tracker.push(&[shape(100.), shape(400.)]);
        tracker.push(&[shape(100.), shape(250.), shape(400.)]);
        let damage = tracker.damage(1).unwrap();
        assert!(damage.x <= 249. && damage.w > 0.);
        assert!(damage.w < 1920.);
    }

    #[test]
    fn changed_clip_includes_the_affected_draws() {
        let mut tracker = Tracker::default();
        tracker.push(&[Draw::Clip(None), shape(100.)]);
        tracker.push(&[Draw::Clip(Some(Rect::new(0., 0., 50., 50.))), shape(100.)]);
        let damage = tracker.damage(1).unwrap();
        assert!(damage.x <= 99. && damage.x + damage.w >= 201.);
        assert!(damage.y <= 299. && damage.y + damage.h >= 401.);
        assert!(damage.w < 1920.);
        tracker.reset();
        assert!(tracker.damage(1).is_none());
    }

    #[test]
    fn changed_wallpaper_forces_a_full_redraw() {
        let mut tracker = Tracker::default();
        tracker.push(&[wallpaper("wallpapers/dunes.jpg"), shape(100.)]);
        tracker.push(&[wallpaper("wallpapers/other.jpg"), shape(100.)]);
        let damage = tracker.damage(1).unwrap();
        assert!(damage.w >= 1920. && damage.h >= 1080.);
    }

    #[test]
    fn changed_text_redraws_its_line_band() {
        let mut tracker = Tracker::default();
        let style = TextStyle::new(24.);
        let text = |value: &str| {
            Draw::Text(
                value.into(),
                Rect::new(100., 500., 300., 30.),
                style,
                [1.; 4],
                false,
            )
        };
        tracker.push(&[text("Home"), shape(100.)]);
        tracker.push(&[text("Apps"), shape(100.)]);
        let damage = tracker.damage(1).unwrap();
        assert_eq!(damage.x, 0.);
        assert_eq!(damage.w, 1920.);
        assert!(damage.y <= 476. && damage.y + damage.h >= 554.);
    }
}
