//! Keyboard handling shared by prompts containing just buttons.

pub(super) enum ButtonKey<T> {
    Focus(T),
    Press(T),
}

pub(super) fn button_key<T: Copy + Eq>(
    ev: &gpui::KeyDownEvent,
    stops: &[T],
    focus: Option<T>,
    enter: Option<T>,
) -> Option<ButtonKey<T>> {
    let key = ev.keystroke.key.as_str();
    let m = ev.keystroke.modifiers;
    if stops.is_empty() || m.control || m.alt || m.platform || m.function || (m.shift && key != "tab") {
        return None;
    }
    let at = focus.and_then(|v| stops.iter().position(|&s| s == v));
    let n = stops.len();
    let index = match key {
        "tab" | "left" | "right" | "up" | "down" => {
            if m.shift || key == "left" || key == "up" {
                (at.unwrap_or(0) + n - 1) % n
            } else {
                at.map_or(0, |i| (i + 1) % n)
            }
        }
        "home" => 0,
        "end" => n - 1,
        "space" | "enter" if !ev.is_held => {
            // A key left down across two prompts must never answer the second.
            let action = at.map(|i| stops[i]).or_else(|| {
                enter.filter(|v| key == "enter" && stops.contains(v))
            })?;
            return Some(ButtonKey::Press(action));
        }
        _ => return None,
    };
    Some(ButtonKey::Focus(stops[index]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(s: &str, is_held: bool) -> gpui::KeyDownEvent {
        gpui::KeyDownEvent { keystroke: gpui::Keystroke::parse(s).unwrap(), is_held }
    }

    #[test]
    fn buttons_wrap_in_both_directions_and_skip_hidden_actions() {
        let row = [2, 4, 7];
        for (stroke, from, to) in [
            ("tab", None, 2), ("shift-tab", None, 7), ("left", Some(2), 7),
            ("right", Some(7), 2), ("tab", Some(4), 7), ("end", Some(2), 7),
        ] {
            assert!(matches!(button_key(&key(stroke, false), &row, from, None), Some(ButtonKey::Focus(x)) if x == to));
        }
        assert!(button_key(&key("tab", false), &[], None::<usize>, None).is_none());
        assert!(button_key(&key("enter", false), &[2], Some(4), Some(7)).is_none());
    }

    #[test]
    fn actions_require_an_explicit_press_or_an_enabled_enter_default() {
        let row = [2, 4, 7];
        assert!(matches!(button_key(&key("enter", false), &row, None, Some(7)), Some(ButtonKey::Press(7))));
        assert!(button_key(&key("enter", false), &row, None, None).is_none());
        assert!(button_key(&key("space", false), &row, None, Some(7)).is_none());
        assert!(button_key(&key("ctrl-enter", false), &row, Some(2), Some(7)).is_none());
        for stroke in ["space", "enter"] {
            assert!(matches!(button_key(&key(stroke, false), &row, Some(4), Some(7)), Some(ButtonKey::Press(4))));
            assert!(button_key(&key(stroke, true), &row, Some(4), Some(7)).is_none());
        }
    }
}
