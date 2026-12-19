//! Moving through a window's controls with the keyboard, as in Windows 11: Tab goes from control to
//! control, and a set of choices (the styles, a card's colors) is one stop, with the arrow keys inside it.

/// A control and its place: left, top, right, bottom.
pub type Spot<T> = (T, f32, f32, f32, f32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

/// The control Tab goes to from `now` (Shift+Tab: `back`), around at the ends. `group` says which set a
/// control belongs to, if any; Tab enters a set at its `chosen` control, or else its first.
pub fn next<T: Copy + PartialEq>(spots: &[Spot<T>], now: Option<T>, back: bool, group: impl Fn(T) -> Option<u8>, chosen: impl Fn(T) -> bool) -> Option<T> {
    let mut stops: Vec<(Option<u8>, T)> = Vec::new();
    let mut place = None;
    for &(id, ..) in spots {
        let set = group(id);
        let at = match stops.iter().position(|s| set.is_some() && s.0 == set) {
            Some(at) => {
                if chosen(id) {
                    stops[at].1 = id;
                }
                at
            }
            None => {
                stops.push((set, id));
                stops.len() - 1
            }
        };
        if now == Some(id) {
            place = Some(at);
        }
    }
    let last = stops.len().checked_sub(1)?;
    let to = match (place, back) {
        (None, false) => 0,
        (None, true) => last,
        (Some(p), false) => if p == last { 0 } else { p + 1 },
        (Some(p), true) => if p == 0 { last } else { p - 1 },
    };
    Some(stops[to].1)
}

/// The control an arrow key goes to inside the set `now` belongs to; None at its edge.
pub fn within<T: Copy + PartialEq>(spots: &[Spot<T>], now: T, dir: Dir, group: impl Fn(T) -> Option<u8>) -> Option<T> {
    let set = group(now)?;
    let all: Vec<&Spot<T>> = spots.iter().filter(|s| group(s.0) == Some(set)).collect();
    let at = all.iter().position(|s| s.0 == now)?;
    let (x, top) = (all[at].1, all[at].2);
    match dir {
        Dir::Left => at.checked_sub(1).map(|i| all[i].0),
        Dir::Right => all.get(at + 1).map(|s| s.0),
        Dir::Up | Dir::Down => {
            // The next line that way, and in it the control nearest to this one.
            let past = |s: &&&Spot<T>| if dir == Dir::Down { s.2 > top } else { s.2 < top };
            let far = |s: &Spot<T>| ((s.2 - top).abs(), (s.1 - x).abs());
            all.iter().filter(past).min_by(|a, b| far(a).partial_cmp(&far(b)).unwrap_or(std::cmp::Ordering::Equal)).map(|s| s.0)
        }
    }
}

/// How far to scroll a page that shows `view` of its height, so `top` to `bottom` is in sight with
/// `margin` around it. Stays put when it already is.
pub fn scroll_to(scroll: f32, view: f32, top: f32, bottom: f32, margin: f32) -> f32 {
    if top - margin < scroll {
        (top - margin).max(0.0)
    } else if bottom + margin > scroll + view {
        bottom + margin - view
    } else {
        scroll
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A button, a grid of five colors in lines of three, and a toggle.
    fn page() -> Vec<Spot<u32>> {
        let cell = |id: u32, col: f32, line: f32| (id, col * 40.0, 100.0 + line * 40.0, col * 40.0 + 32.0, 132.0 + line * 40.0);
        vec![(1, 0.0, 0.0, 100.0, 32.0), cell(10, 0.0, 0.0), cell(11, 1.0, 0.0), cell(12, 2.0, 0.0), cell(13, 0.0, 1.0), cell(14, 1.0, 1.0), (2, 0.0, 300.0, 40.0, 320.0)]
    }

    fn group(id: u32) -> Option<u8> {
        (id >= 10).then_some(0)
    }

    #[test]
    fn tab_goes_around_and_takes_a_set_as_one_stop() {
        let p = page();
        let go = |now, back| next(&p, now, back, group, |id| id == 12);
        assert_eq!(go(None, false), Some(1));
        assert_eq!(go(Some(1), false), Some(12)); // the chosen color, not the first
        assert_eq!(go(Some(12), false), Some(2));
        assert_eq!(go(Some(10), false), Some(2)); // from anywhere in the set
        assert_eq!(go(Some(2), false), Some(1));
        assert_eq!(go(None, true), Some(2));
        assert_eq!(go(Some(2), true), Some(12));
        assert_eq!(go(Some(13), true), Some(1));
        assert_eq!(go(Some(1), true), Some(2));
    }

    #[test]
    fn tab_enters_a_set_without_a_choice_at_its_first_and_survives_a_control_that_went_away() {
        let p = page();
        assert_eq!(next(&p, Some(1), false, group, |_| false), Some(10));
        assert_eq!(next(&p, Some(99), false, |_| None, |_| false), Some(1));
        assert_eq!(next::<u32>(&[], None, false, group, |_| false), None);
    }

    #[test]
    fn arrows_move_inside_a_set_and_stop_at_its_edge() {
        let p = page();
        let go = |now, dir| within(&p, now, dir, group);
        assert_eq!(go(10, Dir::Right), Some(11));
        assert_eq!(go(12, Dir::Right), Some(13)); // on to the next line
        assert_eq!(go(13, Dir::Left), Some(12));
        assert_eq!(go(10, Dir::Left), None);
        assert_eq!(go(14, Dir::Right), None);
        assert_eq!(go(11, Dir::Down), Some(14));
        assert_eq!(go(12, Dir::Down), Some(14)); // the nearest in a shorter line
        assert_eq!(go(13, Dir::Up), Some(10));
        assert_eq!(go(10, Dir::Up), None);
        assert_eq!(go(1, Dir::Down), None); // not in a set
    }

    #[test]
    fn the_page_scrolls_only_as_far_as_needed() {
        assert_eq!(scroll_to(0.0, 400.0, 100.0, 132.0, 20.0), 0.0);
        assert_eq!(scroll_to(0.0, 400.0, 500.0, 532.0, 20.0), 152.0);
        assert_eq!(scroll_to(300.0, 400.0, 100.0, 132.0, 20.0), 80.0);
        assert_eq!(scroll_to(300.0, 400.0, 0.0, 32.0, 20.0), 0.0);
    }
}
