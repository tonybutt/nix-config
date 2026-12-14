const INDEX: &str = include_str!("../index.html");
const JAM: &str = include_str!("../jam.html");
const HEART: &str = include_str!("../heart.html");
const STOCK: &str = include_str!("../stock.html");

fn style(page: &str) -> &str {
    let start = page.find("<style>").unwrap();
    &page[start..page.find("</style>").unwrap()]
}

#[test]
fn index_shows_song_and_art() {
    for needle in [
        "track.art",
        "onerror",
        "@keyframes marquee",
        " — ",
        "songIn.textContent",
    ] {
        assert!(INDEX.contains(needle), "{needle}");
    }
    assert!(!INDEX.contains("innerHTML"));
}

#[test]
fn jam_transparent_background() {
    let start = JAM.find("html, body {").unwrap();
    let rule = &JAM[start..start + JAM[start..].find('}').unwrap()];
    assert!(rule.contains("background: transparent"));
}

#[test]
fn jam_polls_state_json() {
    assert!(JAM.contains(r#"fetch("state.json""#));
    assert!(JAM.contains(r#"cache: "no-store""#));
    assert!(!JAM.contains(r#""/state.json""#));
    assert!(JAM.contains("jam.svg?v="));
    assert!(JAM.contains("Join my Jam"));
}

#[test]
fn jam_tokens_exactly_once() {
    for token in ["@ok@", "@bg@", "@fg@"] {
        assert_eq!(JAM.matches(token).count(), 1, "{token}");
    }
    for token in ["@warn@", "@bad@"] {
        assert!(!JAM.contains(token), "{token}");
    }
    assert!(JAM.contains("--ok:@ok@; --bg:@bg@; --fg:@fg@;"));
}

#[test]
fn jam_is_self_contained() {
    assert!(!JAM.contains("http://") && !JAM.contains("https://"));
    assert!(!JAM.contains("innerHTML"));
    assert!(JAM.contains("prefers-reduced-motion"));
    let css = style(JAM);
    let hex = css
        .match_indices('#')
        .any(|(i, _)| css[i + 1..].starts_with(|c: char| c.is_ascii_hexdigit()));
    assert!(!hex);
    assert!(!css.contains("rgb(") && !css.contains("rgba("));
}

#[test]
fn jam_has_all_kaomoji() {
    for face in ["♪(´ε｀ )", "(￣▽￣)ノ♪", "ヾ(＾∇＾)", "(◕‿◕)♪"] {
        assert!(JAM.contains(face), "{face}");
    }
    assert_eq!(JAM.matches("8000").count(), 1);
}

#[test]
fn index_catjam_respects_stale_and_motion() {
    for needle in [
        r#"pill.classList.remove("catjam-on")"#,
        ".catjam { display: none !important; }",
    ] {
        assert!(INDEX.contains(needle), "{needle}");
    }
}

#[test]
fn index_catjam_element() {
    for needle in [
        r#"id="catjam""#,
        "https://cdn.betterttv.net/emote/5f1b0186cf6d2144653d2970/2x",
        "#pill.catjam-on .catjam",
        r#"classList.toggle("catjam-on", s.catjam === true)"#,
    ] {
        assert!(INDEX.contains(needle), "{needle}");
    }
    assert_eq!(INDEX.matches("https://").count(), 1);
    assert!(!INDEX.contains("innerHTML"));
}

#[test]
fn index_has_no_heart() {
    assert!(!INDEX.contains(r#"id="hr""#));
    assert!(!INDEX.contains("hr-on"));
}

#[test]
fn heart_tokens_exactly_once() {
    for token in ["@bad@", "@bg@", "@fg@"] {
        assert_eq!(HEART.matches(token).count(), 1, "{token}");
    }
    assert!(HEART.contains("--bad:@bad@; --bg:@bg@; --fg:@fg@;"));
}

#[test]
fn heart_transparent_background() {
    let start = HEART.find("html, body {").unwrap();
    let rule = &HEART[start..start + HEART[start..].find('}').unwrap()];
    assert!(rule.contains("background: transparent"));
}

#[test]
fn heart_polls_and_pulses() {
    assert!(HEART.contains(r#"fetch("state.json""#));
    assert!(HEART.contains(r#"cache: "no-store""#));
    assert!(HEART.contains("--period"));
    assert!(HEART.contains("prefers-reduced-motion"));
}

#[test]
fn heart_is_self_contained() {
    assert!(!HEART.contains("innerHTML"));
    assert!(!HEART.contains("http://") && !HEART.contains("https://"));
    let css = style(HEART);
    let hex = css
        .match_indices('#')
        .any(|(i, _)| css[i + 1..].starts_with(|c: char| c.is_ascii_hexdigit()));
    assert!(!hex);
    assert!(!css.contains("rgb(") && !css.contains("rgba("));
}

#[test]
fn stock_tokens_exactly_once() {
    for t in ["@ok@", "@bad@", "@bg@", "@fg@"] {
        assert_eq!(STOCK.matches(t).count(), 1, "{t}");
    }
    assert!(STOCK.contains("--ok:@ok@; --bad:@bad@; --bg:@bg@; --fg:@fg@;"));
}

#[test]
fn stock_transparent_background() {
    let start = STOCK.find("html, body {").unwrap();
    let rule = &STOCK[start..start + STOCK[start..].find('}').unwrap()];
    assert!(rule.contains("background: transparent"));
}

#[test]
fn stock_cells_do_not_wrap() {
    let start = STOCK.find(".card {").unwrap();
    let rule = &STOCK[start..start + STOCK[start..].find('}').unwrap()];
    assert!(rule.contains("white-space: nowrap"));
    assert!(STOCK.contains("width: 300px"));
}

#[test]
fn stock_polls_and_renders() {
    for n in [
        r#"fetch("state.json""#,
        r#"cache: "no-store""#,
        "if (id < applied) return;",
        "toFixed(2)",
        "textContent",
        "s.stocks",
        "createElement",
        "▲",
        "▼",
        "prefers-reduced-motion",
    ] {
        assert!(STOCK.contains(n), "{n}");
    }
    assert!(
        !STOCK.contains("innerHTML") && !STOCK.contains("http://") && !STOCK.contains("https://")
    );
}

#[test]
fn stock_does_not_reappend_each_poll() {
    assert!(STOCK.contains("animationend"));
    assert!(!STOCK.contains("card.append(r.sym, r.price, r.chg)"));
    assert!(STOCK.contains("card.children"));
}

#[test]
fn stock_css_uses_tokens_only() {
    let css = style(STOCK);
    let hex = css
        .match_indices('#')
        .any(|(i, _)| css[i + 1..].starts_with(|c: char| c.is_ascii_hexdigit()));
    assert!(!hex);
    assert!(!css.contains("rgb(") && !css.contains("rgba("));
}

const STEPS: &str = include_str!("../steps.html");

#[test]
fn steps_tokens_exactly_once() {
    for t in ["@ok@", "@accent@", "@bg@", "@fg@"] {
        assert_eq!(STEPS.matches(t).count(), 1, "{t}");
    }
}

#[test]
fn steps_polls_and_renders() {
    for n in [
        r#"fetch("state.json""#,
        r#"cache: "no-store""#,
        "if (id < applied) return;",
        "Math.min(",
        "toLocaleString(\"en-US\")",
        "textContent",
        "prefers-reduced-motion",
    ] {
        assert!(STEPS.contains(n), "{n}");
    }
    assert!(
        !STEPS.contains("innerHTML") && !STEPS.contains("http://") && !STEPS.contains("https://")
    );
}

#[test]
fn steps_lists_activities() {
    for n in [
        "activities",
        "createElement(",
        "1609.344",
        "replaceChildren(",
    ] {
        assert!(STEPS.contains(n), "{n}");
    }
    assert!(!STEPS.contains("fmtDur"));
    assert!(
        !STEPS.contains("innerHTML") && !STEPS.contains("http://") && !STEPS.contains("https://")
    );
}

#[test]
fn steps_shows_goal() {
    for n in [r#"id="goal""#, r#"" / ""#] {
        assert!(STEPS.contains(n), "{n}");
    }
}

const BRAND: &str = include_str!("../brand.html");

#[test]
fn brand_is_self_contained() {
    assert!(!BRAND.contains("http://") && !BRAND.contains("https://"));
    assert!(!BRAND.contains("<script") && !BRAND.contains("innerHTML"));
    assert!(!BRAND.contains('@'), "brand page takes no stylix tokens");
}

#[test]
fn brand_fills_frame_in_black() {
    let start = BRAND.find("html, body {").unwrap();
    let rule = &BRAND[start..start + BRAND[start..].find('}').unwrap()];
    assert!(rule.contains("background: var(--black)"));
    assert!(rule.contains("overflow: hidden"));
    assert!(BRAND.contains("--black: #000000;"));
}

#[test]
fn brand_uses_tiberius_palette() {
    for c in ["#ff5f15", "#d9541f", "#005f70", "#c8c8c8"] {
        assert!(BRAND.contains(c), "{c}");
    }
}

#[test]
fn brand_inlines_both_logos() {
    assert!(BRAND.contains(r#"viewBox="0 0 2524 393""#));
    assert!(BRAND.contains(r#"aria-label="Grail""#));
    assert!(BRAND.contains(r#"viewBox="0 0 184 26""#));
    assert!(BRAND.contains(r#"aria-label="Tiberius""#));
    assert!(!BRAND.contains("{fill}") && !BRAND.contains("#FFFFFF"));
}
