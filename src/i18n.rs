//! Interface language (German / English), chosen in the settings.

use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lang {
    #[default]
    De,
    En,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::De, Lang::En];

    /// Each language is named in itself, so it can be found in either language.
    pub fn name(self) -> &'static str {
        match self {
            Lang::De => "Deutsch",
            Lang::En => "English",
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

pub fn get() -> Lang {
    if CURRENT.load(Ordering::Relaxed) == 1 {
        Lang::En
    } else {
        Lang::De
    }
}

pub fn en() -> bool {
    get() == Lang::En
}

/// Pick the German or English text.
pub fn t(de: &'static str, en: &'static str) -> &'static str {
    if self::en() {
        en
    } else {
        de
    }
}

/// `format!` with a German and an English template.
#[macro_export]
macro_rules! tf {
    ($de:literal, $en:literal $(, $a:expr)* $(,)?) => {
        if $crate::i18n::en() { format!($en $(, $a)*) } else { format!($de $(, $a)*) }
    };
}
