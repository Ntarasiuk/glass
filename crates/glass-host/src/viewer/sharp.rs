//! Sharp text's lossless pictures in the native viewer: which are on top of each stream's
//! video. The host sends a whole picture first, then the parts of it that changed, so the
//! pictures under a part are kept while the video covers them: the host counts on them.

use glass_proto::MAX_STREAMS;

use super::Lossless;

/// More pictures on one stream than this: a whole one is asked for, to start over.
const MAX_LAYERS: usize = 64;

#[derive(Default)]
pub struct Stack {
    /// Per stream: a whole picture, then parts of later ones, in the order they go on top.
    layers: Vec<Lossless>,
    /// Parts of refreshes that aren't all here yet.
    waiting: Vec<Lossless>,
    /// When the newest change each stream's video shows was captured.
    changed: [u64; MAX_STREAMS],
}

#[derive(Debug, PartialEq)]
pub enum Added {
    Shown,
    /// Its refresh has more parts on the way.
    Waiting,
    /// Can't be shown (overtaken by the video, or nothing to go on): the host has to start
    /// over with a whole picture (`losslessReset`).
    Reset,
}

impl Stack {
    /// The video shows another picture, captured then: what's on top no longer matches it.
    pub fn changed(&mut self, stream: usize, capture_us: u64) {
        if let Some(at) = self.changed.get_mut(stream) {
            *at = capture_us;
        }
    }

    /// `l`, one of the `parts` its refresh came in.
    pub fn add(&mut self, l: Lossless, parts: usize) -> Added {
        let (stream, capture_us, fw, fh) = (l.stream, l.capture_us, l.fw, l.fh);
        self.waiting.push(l);
        let same = |o: &Lossless| o.stream == stream && o.capture_us == capture_us;
        if self.waiting.iter().filter(|o| same(o)).count() < parts {
            return Added::Waiting;
        }
        let all: Vec<Lossless> = self.waiting.extract_if(.., |o| same(o)).collect();
        let whole = |o: &Lossless| o.x == 0 && o.y == 0 && o.w == o.fw && o.h == o.fh;
        let base = self.layers.iter().any(|o| o.stream == stream && whole(o) && o.fw == fw && o.fh == fh);
        let overtaken = self.changed.get(stream).is_none_or(|at| capture_us < *at);
        if overtaken || !(base || all.iter().any(whole)) {
            return Added::Reset;
        }
        for l in all {
            // One it covers (a whole picture covers them all) is gone for good.
            self.layers.retain(|o| {
                o.stream != stream || !(whole(&l) || (o.x >= l.x && o.y >= l.y && o.x + o.w <= l.x + l.w && o.y + o.h <= l.y + l.h))
            });
            self.layers.push(l);
        }
        if self.layers.iter().filter(|o| o.stream == stream).count() > MAX_LAYERS {
            self.layers.retain(|o| o.stream != stream);
            return Added::Reset;
        }
        Added::Shown
    }

    /// Every picture held, in drawing order, and whether it's on top of its video now.
    pub fn pictures(&self) -> impl Iterator<Item = (&Lossless, bool)> {
        let mut newest = [0; MAX_STREAMS];
        for l in &self.layers {
            newest[l.stream] = l.capture_us.max(newest[l.stream]);
        }
        self.layers.iter().map(move |l| (l, newest[l.stream] >= self.changed[l.stream]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(x: u32, w: u32, capture_us: u64) -> Lossless {
        Lossless { stream: 0, x, y: 0, w, h: 10, fw: 100, fh: 10, capture_us, png: Default::default() }
    }
    fn shown(s: &Stack) -> Vec<(u32, u32)> {
        s.pictures().filter(|p| p.1).map(|(l, _)| (l.x, l.w)).collect()
    }

    #[test]
    fn a_part_goes_back_on_the_picture_it_belongs_to() {
        let mut s = Stack::default();
        assert_eq!(s.add(part(0, 100, 10), 1), Added::Shown);
        s.changed(0, 20);
        assert!(shown(&s).is_empty(), "the video moved on");
        assert_eq!(s.add(part(5, 2, 20), 1), Added::Shown);
        assert_eq!(shown(&s), [(0, 100), (5, 2)], "all of it is sharp again, not just the part");
        assert_eq!(s.add(part(4, 9, 21), 1), Added::Shown);
        assert_eq!(shown(&s), [(0, 100), (4, 9)], "one that's covered goes");
        assert_eq!(s.add(part(0, 100, 22), 1), Added::Shown);
        assert_eq!(shown(&s), [(0, 100)]);
    }

    #[test]
    fn a_refresh_in_parts_shows_once_it_is_all_here() {
        let mut s = Stack::default();
        s.add(part(0, 100, 10), 1);
        s.changed(0, 20);
        assert_eq!(s.add(part(5, 2, 20), 2), Added::Waiting);
        assert!(shown(&s).is_empty(), "not next to what was there before");
        assert_eq!(s.add(part(50, 2, 20), 2), Added::Shown);
        assert_eq!(shown(&s), [(0, 100), (5, 2), (50, 2)]);
    }

    #[test]
    fn what_cannot_be_shown_asks_for_a_whole_picture() {
        let mut s = Stack::default();
        assert_eq!(s.add(part(5, 2, 10), 1), Added::Reset, "nothing to go on");
        s.changed(0, 20);
        assert_eq!(s.add(part(0, 100, 19), 1), Added::Reset, "overtaken");
        s.add(part(0, 100, 20), 1);
        assert!((0..MAX_LAYERS as u32).any(|x| s.add(part(x, 1, 21 + x as u64), 1) == Added::Reset), "too many");
        assert!(shown(&s).is_empty());
    }
}
