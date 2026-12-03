//! Language selection for desktop and terminal messages.

use std::sync::LazyLock;

static SIMPLIFIED_CHINESE: LazyLock<bool> = LazyLock::new(|| {
    let locale = std::env::var("DISKTREE_LANG")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(sys_locale::get_locale);
    locale.as_deref().is_some_and(is_simplified_chinese)
});

fn is_simplified_chinese(locale: &str) -> bool {
    let tag = locale.trim().split(['.', '@']).next().unwrap_or_default();
    let mut parts = tag.split(['-', '_']);
    if !parts
        .next()
        .is_some_and(|part| part.eq_ignore_ascii_case("zh"))
    {
        return false;
    }
    parts.next().is_none_or(|part| {
        ["Hans", "CN", "SG"]
            .iter()
            .any(|simplified| part.eq_ignore_ascii_case(simplified))
    })
}

pub fn simplified_chinese() -> bool {
    *SIMPLIFIED_CHINESE
}

pub fn tr(english: &'static str, chinese: &'static str) -> &'static str {
    if simplified_chinese() {
        chinese
    } else {
        english
    }
}

/// Format one locale at runtime while checking both templates at compile time.
#[macro_export]
macro_rules! tr_format {
    ($english:literal, $chinese:literal $(, $($args:tt)*)?) => {
        if $crate::locale::simplified_chinese() {
            format!($chinese $(, $($args)*)?)
        } else {
            format!($english $(, $($args)*)?)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::is_simplified_chinese;

    #[test]
    fn recognises_simplified_chinese_locale_names() {
        for locale in ["zh", "zh_CN.UTF-8", "zh-SG", "zh-Hans-CN", "ZH-hans"] {
            assert!(is_simplified_chinese(locale), "{locale}");
        }
        for locale in ["en", "C.UTF-8", "ja-JP", "zh_TW", "zh-HK", "zh-Hant-CN"]
        {
            assert!(!is_simplified_chinese(locale), "{locale}");
        }
    }
}
