//! Lucide icon constants. Codepoints come from lucide-static 1.94.0 `font/info.json`;
//! the glyphs live in `assets/fonts/lucide-subset.ttf` (see its README). Render them with
//! `fonts::icon(size)`: in the text fonts these codepoints belong to other glyphs.

pub const SEARCH: &str = "\u{e151}"; // search
pub const CHEVRON_DOWN: &str = "\u{e06d}"; // chevron-down
pub const CHEVRON_RIGHT: &str = "\u{e06f}"; // chevron-right
pub const FOLDER: &str = "\u{e0d7}"; // folder
pub const FOLDER_OPEN: &str = "\u{e247}"; // folder-open
pub const FOLDER_PLUS: &str = "\u{e0d9}"; // folder-plus
pub const TRASH: &str = "\u{e18e}"; // trash-2
pub const COPY: &str = "\u{e09e}"; // copy
pub const CHECK: &str = "\u{e06c}"; // check
pub const EXTERNAL_LINK: &str = "\u{e0b9}"; // external-link
pub const SESSIONS: &str = "\u{e408}"; // list-tree
pub const OVERVIEW: &str = "\u{e1c1}"; // layout-dashboard
pub const ALERT: &str = "\u{e193}"; // triangle-alert
pub const SHIELD: &str = "\u{e1ff}"; // shield-check
pub const INBOX: &str = "\u{e0f7}"; // inbox
pub const LOADER: &str = "\u{e10a}"; // loader-circle
pub const COINS: &str = "\u{e097}"; // coins
pub const USERS: &str = "\u{e1a4}"; // users
pub const LIST_CHECKS: &str = "\u{e1d0}"; // list-checks
pub const FILE_TEXT: &str = "\u{e0cc}"; // file-text
pub const POINTER: &str = "\u{e120}"; // mouse-pointer-click
pub const FILTER_X: &str = "\u{e3b5}"; // filter-x
pub const UPDATE: &str = "\u{e078}"; // circle-arrow-down

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_one_private_use_char() {
        for icon in [
            SEARCH,
            CHEVRON_DOWN,
            CHEVRON_RIGHT,
            FOLDER,
            FOLDER_OPEN,
            FOLDER_PLUS,
            TRASH,
            COPY,
            CHECK,
            EXTERNAL_LINK,
            SESSIONS,
            OVERVIEW,
            ALERT,
            SHIELD,
            INBOX,
            LOADER,
            COINS,
            USERS,
            LIST_CHECKS,
            FILE_TEXT,
            POINTER,
            FILTER_X,
            UPDATE,
        ] {
            let mut chars = icon.chars();
            let c = chars.next().unwrap();
            assert!(chars.next().is_none());
            assert!(('\u{e000}'..='\u{f8ff}').contains(&c));
        }
    }
}
