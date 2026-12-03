//! Human-readable size, age, and bar formatting helpers.

/// Format a byte count with binary IEC prefixes (`B`, `KiB`, `MiB`, `GiB`,
/// `TiB`).
use disktree_core::locale::tr;
use disktree_core::tr_format;
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else if value >= 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

/// Format an elapsed duration in seconds as a compact relative age string.
pub fn human_age(age_secs: u64) -> String {
    if age_secs < 5 {
        tr("just now", "刚刚").to_owned()
    } else if age_secs < 60 {
        tr_format!("{age_secs}s ago", "{age_secs} 秒前")
    } else if age_secs < 3_600 {
        tr_format!("{}m ago", "{} 分钟前", age_secs / 60)
    } else if age_secs < 86_400 {
        tr_format!("{}h ago", "{} 小时前", age_secs / 3_600)
    } else {
        tr_format!("{}d ago", "{} 天前", age_secs / 86_400)
    }
}

/// Render an ASCII/Unicode usage bar of width `width` for `fraction` in
/// `0.0..=1.0`.
pub fn usage_bar(fraction: f64, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let clamped = fraction.clamp(0.0, 1.0);
    let filled = (clamped * width as f64).round() as usize;
    let filled = filled.min(width);
    let mut out = String::with_capacity(width * 3);
    for _ in 0..filled {
        out.push('█');
    }
    for _ in filled..width {
        out.push('░');
    }
    out
}
