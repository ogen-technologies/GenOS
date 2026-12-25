//! Bounded search index rebuilt on edits, never while painting/scrolling.
use super::*;
use crate::state::scroll::Scroll;
const CAPACITY: usize = 1024;
pub(crate) struct ZoneList {
    indices: [u16; CAPACITY],
    len: usize,
    pub scroll: Scroll,
}
impl ZoneList {
    pub const fn new() -> Self {
        Self {
            indices: [0; CAPACITY],
            len: 0,
            scroll: Scroll::new(),
        }
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn get(&self, index: usize) -> Option<TimeZone> {
        self.indices
            .get(index)
            .filter(|_| index < self.len)
            .and_then(|i| TimeZone::at(usize::from(*i)))
    }
    pub fn max(&self, viewport: crate::Rect) -> i32 {
        (self.len as i32 * 46 - viewport.h).max(0)
    }
    pub fn refresh(&mut self, query: &str, selected: TimeZone, viewport: crate::Rect) {
        self.len = 0;
        let normalize = |b: u8| {
            if matches!(b, b'_' | b'/') {
                b' '
            } else {
                b.to_ascii_lowercase()
            }
        };
        let query = query.trim().as_bytes();
        for i in 0..TimeZone::count().min(CAPACITY) {
            let zone = TimeZone::at(i).expect("bounded IANA index");
            if query.is_empty()
                || zone.name().as_bytes().windows(query.len()).any(|part| {
                    part.iter()
                        .zip(query)
                        .all(|(a, b)| normalize(*a) == normalize(*b))
                })
            {
                self.indices[self.len] = i as u16;
                self.len += 1;
            }
        }
        let index = if query.is_empty() {
            self.indices[..self.len]
                .iter()
                .position(|i| usize::from(*i) == selected.index())
                .unwrap_or(0)
        } else {
            0
        };
        self.scroll
            .set_offset((index as i32 * 46 - 46).max(0), self.max(viewport));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_covers_iana_and_search_accepts_city_spaces() {
        assert!(TimeZone::count() <= CAPACITY);
        let viewport = crate::layout::setup::zone_viewport(false);
        let mut list = ZoneList::new();
        list.refresh("", TimeZone::PARIS, viewport);
        assert_eq!(list.len(), TimeZone::count());
        assert!(list.scroll.offset() > 0);
        list.refresh("new york", TimeZone::PARIS, viewport);
        assert_eq!(list.len(), 1);
        assert_eq!(list.get(0).unwrap().name(), "America/New_York");
        list.refresh("not-a-real-timezone", TimeZone::PARIS, viewport);
        assert_eq!(list.len(), 0);
        assert!(list.get(0).is_none());
        assert_eq!(list.scroll.offset(), 0);
    }
}
