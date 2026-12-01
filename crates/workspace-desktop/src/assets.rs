use gpui::{AssetSource, SharedString};
use std::borrow::Cow;

pub(crate) struct Assets;

const BRAND: &[(&str, &[u8])] = &[
    (
        "brand/wordmark-light.svg",
        include_bytes!("../../../design/brand/logo/wordmark-two-tone-light.svg"),
    ),
    (
        "brand/wordmark-dark.svg",
        include_bytes!("../../../design/brand/logo/wordmark-two-tone-dark.svg"),
    ),
    (
        "brand/symbol-light.svg",
        include_bytes!("../../../design/brand/logo/symbol-light.svg"),
    ),
    (
        "brand/symbol-dark.svg",
        include_bytes!("../../../design/brand/logo/symbol-dark.svg"),
    ),
];

// Small, original line drawings. GPUI caches each rasterized SVG at its display size.
const DRAWINGS: &[(&str, &str)] = &[
    ("ready", r#"<circle cx="12" cy="12" r="6"/>"#),
    (
        "blocked",
        r#"<circle cx="12" cy="12" r="8"/><path d="M8 12h8"/>"#,
    ),
    (
        "disconnected",
        r#"<circle cx="12" cy="12" r="8" stroke-dasharray="2 4"/>"#,
    ),
    (
        "attention",
        r#"<circle cx="12" cy="12" r="8"/><path d="M10 9a2 2 0 1 1 3 2c-1 1-1 1-1 2m0 3v.1"/>"#,
    ),
    (
        "overview",
        r#"<rect x="4" y="4" width="16" height="16" rx="4"/><path d="M4 10h16M10 10v10"/>"#,
    ),
    (
        "project",
        r#"<rect x="3" y="3" width="7" height="7" rx="2"/><rect x="14" y="3" width="7" height="7" rx="2"/><rect x="3" y="14" width="7" height="7" rx="2"/><rect x="14" y="14" width="7" height="7" rx="2"/>"#,
    ),
    (
        "task",
        r#"<rect x="5" y="4" width="14" height="16" rx="4"/><path d="M9 10h6M9 14h4"/>"#,
    ),
    (
        "team",
        r#"<circle cx="9" cy="8" r="3"/><path d="M3 20v-2a6 6 0 0 1 12 0v2M16 5a3 3 0 0 1 0 6m2 3a5 5 0 0 1 3 4v2"/>"#,
    ),
    (
        "agent",
        r#"<rect x="4" y="7" width="16" height="13" rx="4"/><path d="M12 3v4M8 12v2m8-2v2m-7 3h6"/>"#,
    ),
    (
        "memory",
        r#"<path d="M12 5C8 3 5 3 3 4v15c3-1 6-1 9 1 3-2 6-2 9-1V4c-2-1-5-1-9 1v15"/>"#,
    ),
    (
        "brain",
        r#"<path d="M9 4a3 3 0 0 0-3 3 3 3 0 0 0-2 5 3 3 0 0 0 2 5 3 3 0 0 0 6 1V5a2 2 0 0 0-3-1Z"/><path d="M15 4a3 3 0 0 1 3 3 3 3 0 0 1 2 5 3 3 0 0 1-2 5 3 3 0 0 1-6 1M12 9h2m-2 5h3"/>"#,
    ),
    ("activity", r#"<path d="M3 12h4l3-7 4 14 3-7h4"/>"#),
    (
        "fold",
        r#"<path d="M12 3v6m0 0-3-3m3 3 3-3M12 21v-6m0 0-3 3m3-3 3 3M4 12h16"/>"#,
    ),
    (
        "clock",
        r#"<circle cx="12" cy="12" r="8"/><path d="M12 8v4l3 2"/>"#,
    ),
    (
        "git",
        r#"<circle cx="6" cy="5" r="2"/><circle cx="6" cy="19" r="2"/><circle cx="18" cy="5" r="2"/><path d="M6 7v10m12-10a9 9 0 0 1-9 9H6"/>"#,
    ),
    (
        "inbox",
        r#"<path d="m3 14 3-9h12l3 9v5H3v-5Zm0 0h5l2 3h4l2-3h5"/>"#,
    ),
    (
        "settings",
        r#"<path d="M4 6h16M4 12h16M4 18h16"/><circle cx="9" cy="6" r="2" fill="white"/><circle cx="15" cy="12" r="2" fill="white"/><circle cx="9" cy="18" r="2" fill="white"/>"#,
    ),
    ("plus", r#"<path d="M12 5v14M5 12h14"/>"#),
    (
        "rename",
        r#"<path d="m5 15 10-10 4 4-10 10-5 1 1-5Zm8-8 4 4"/>"#,
    ),
    ("close", r#"<path d="m6 6 12 12M6 18 18 6"/>"#),
    ("chevron-down", r#"<path d="m6 9 6 6 6-6"/>"#),
    ("chevron-right", r#"<path d="m9 6 6 6-6 6"/>"#),
    ("chevron-left", r#"<path d="m15 6-6 6 6 6"/>"#),
    ("chevron-up", r#"<path d="m6 15 6-6 6 6"/>"#),
    (
        "chevrons-up-down",
        r#"<path d="m8 8 4-4 4 4m-8 8 4 4 4-4"/>"#,
    ),
    ("check", r#"<path d="m5 12 4 4L19 6"/>"#),
    ("arrow-up", r#"<path d="M12 19V5m-6 6 6-6 6 6"/>"#),
    (
        "arrows-left-right",
        r#"<path d="M4 8h15m-4-4 4 4-4 4M20 16H5m4-4-4 4 4 4"/>"#,
    ),
    ("pause", r#"<path d="M8 5v14M16 5v14"/>"#),
    ("play", r#"<path d="m8 4 12 8-12 8Z"/>"#),
    (
        "moon",
        r#"<path d="M20 14A9 9 0 0 1 10 3a9 9 0 1 0 10 11Z"/>"#,
    ),
    (
        "sun",
        r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1 1m12 12 1 1M5 19l1-1M18 6l1-1"/>"#,
    ),
    ("refresh", r#"<path d="M20 10a8 8 0 1 0-1 7M20 4v6h-6"/>"#),
    ("folder", r#"<path d="M3 7V5h7l2 3h9v11H3V7Z"/>"#),
    (
        "spaces",
        r#"<rect x="4" y="4" width="7" height="7" rx="1.5"/><rect x="13" y="4" width="7" height="7" rx="1.5"/><rect x="4" y="13" width="7" height="7" rx="1.5"/><rect x="13" y="13" width="7" height="7" rx="1.5"/>"#,
    ),
    (
        "git-pull-request",
        r#"<circle cx="6" cy="6" r="2.5"/><circle cx="6" cy="18" r="2.5"/><circle cx="18" cy="18" r="2.5"/><path d="M6 8.5v7M18 15.5V9a3 3 0 0 0-3-3h-4"/><path d="m13 3.5-2.5 2.5L13 8.5"/>"#,
    ),
    (
        "git-merge",
        r#"<circle cx="6" cy="5" r="2.5"/><circle cx="6" cy="19" r="2.5"/><circle cx="18" cy="12" r="2.5"/><path d="M6 7.5v9M6 7.5c0 3 3 4.5 9.5 4.5"/>"#,
    ),
    (
        "ellipsis",
        r#"<circle cx="5" cy="12" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/>"#,
    ),
    (
        "search",
        r#"<circle cx="10" cy="10" r="6"/><path d="m15 15 6 6"/>"#,
    ),
    (
        "info",
        r#"<circle cx="12" cy="12" r="9"/><path d="M12 11v6m0-10v.1"/>"#,
    ),
    (
        "circle-check",
        r#"<circle cx="12" cy="12" r="9"/><path d="m8 12 3 3 5-6"/>"#,
    ),
    (
        "circle-x",
        r#"<circle cx="12" cy="12" r="9"/><path d="m9 9 6 6m0-6-6 6"/>"#,
    ),
    (
        "triangle-alert",
        r#"<path d="M12 4 3 20h18L12 4Zm0 6v4m0 3v.1"/>"#,
    ),
    (
        "loader",
        r#"<path d="M12 3v4m0 10v4M3 12h4m10 0h4M5.6 5.6l2.9 2.9m7 7 2.9 2.9M5.6 18.4l2.9-2.9m7-7 2.9-2.9"/>"#,
    ),
    ("loader-circle", r#"<path d="M21 12a9 9 0 1 1-6.2-8.6"/>"#),
    (
        "copy",
        r#"<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15V6a2 2 0 0 1 2-2h8"/>"#,
    ),
    (
        "stop",
        r#"<rect x="6" y="6" width="12" height="12" rx="2"/>"#,
    ),
    (
        "archive",
        r#"<rect x="3" y="4" width="18" height="5" rx="1"/><path d="M5 9v10h14V9M10 13h4"/>"#,
    ),
    (
        "phone",
        r#"<rect x="7" y="3" width="10" height="18" rx="2"/><path d="M11 18h2"/>"#,
    ),
    ("terminal", r#"<path d="m4 17 6-6-6-6M12 19h8"/>"#),
    (
        "book",
        r#"<path d="M4 19.5V5a2 2 0 0 1 2-2h13v16H6.5A2.5 2.5 0 0 0 4 21.5"/><path d="M19 19v3H6.5M8 7h7M8 11h5"/>"#,
    ),
    (
        "lock",
        r#"<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V8a4 4 0 0 1 8 0v3"/>"#,
    ),
    (
        "history",
        r#"<path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5M12 7v5l3 2"/>"#,
    ),
    (
        "shield",
        r#"<path d="M12 3 4 6v6c0 5 3.5 8 8 9 4.5-1 8-4 8-9V6z"/>"#,
    ),
    (
        "pencil",
        r#"<path d="M21.17 6.81a2.82 2.82 0 0 0-3.99-3.99L3.84 16.17a2 2 0 0 0-.5.83l-1.32 4.35a.5.5 0 0 0 .62.62l4.35-1.32a2 2 0 0 0 .83-.5zM15 5l4 4"/>"#,
    ),
    (
        "file-text",
        r#"<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7z"/><path d="M14 2v4a2 2 0 0 0 2 2h4M16 13H8M16 17H8M10 9H8"/>"#,
    ),
    (
        "list-checks",
        r#"<path d="m3 17 2 2 4-4M3 7l2 2 4-4M13 6h8M13 12h8M13 18h8"/>"#,
    ),
    (
        "wrench",
        r#"<path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94z"/>"#,
    ),
    (
        "lock",
        r#"<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V8a4 4 0 0 1 8 0v3"/>"#,
    ),
    (
        "github",
        r#"<path d="M9 19c-4 1.5-4-2-6-2.5M15 21v-3.5a3 3 0 0 0-.9-2.3c3-.3 6-1.5 6-6.6a5 5 0 0 0-1.4-3.6 4.7 4.7 0 0 0-.1-3.5s-1.1-.3-3.6 1.4a12.5 12.5 0 0 0-6.6 0C5.9 1.2 4.8 1.5 4.8 1.5a4.7 4.7 0 0 0-.1 3.5A5 5 0 0 0 3.3 8.6c0 5.1 3 6.3 6 6.6a3 3 0 0 0-.9 2.3V21"/>"#,
    ),
    (
        "people",
        r#"<circle cx="9" cy="8" r="3.5"/><path d="M2.5 20a6.5 6.5 0 0 1 13 0"/><circle cx="17" cy="9" r="2.5"/><path d="M17 14.5a5 5 0 0 1 4.5 5"/>"#,
    ),
    (
        "cloud-off",
        r#"<path d="M3 3l18 18"/><path d="M8 8a5 5 0 0 0-1 9.9h10M20 16.5A4 4 0 0 0 17 10h-1A6 6 0 0 0 10.6 6.2"/>"#,
    ),
    (
        "undo",
        r#"<path d="M9 14 4 9l5-5"/><path d="M4 9h10a6 6 0 0 1 0 12h-3"/>"#,
    ),
    (
        "laptop",
        r#"<rect x="4" y="5" width="16" height="11" rx="1.5"/><path d="M2 19h20"/>"#,
    ),
    (
        "share",
        r#"<circle cx="18" cy="5" r="2.5"/><circle cx="6" cy="12" r="2.5"/><circle cx="18" cy="19" r="2.5"/><path d="M8.2 10.8 15.8 6.2M8.2 13.2l7.6 4.6"/>"#,
    ),
    (
        "ban",
        r#"<circle cx="12" cy="12" r="9"/><path d="M5.6 5.6 18.4 18.4"/>"#,
    ),
    (
        "alert",
        r#"<path d="M12 3 2 20h20z"/><path d="M12 10v4M12 17h0"/>"#,
    ),
    (
        "eye",
        r#"<path d="M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12Z"/><circle cx="12" cy="12" r="3"/>"#,
    ),
    (
        "face-id",
        r#"<path d="M4 8V6a2 2 0 0 1 2-2h2m8 0h2a2 2 0 0 1 2 2v2m0 8v2a2 2 0 0 1-2 2h-2m-8 0H6a2 2 0 0 1-2-2v-2"/><path d="M9 9v1m6-1v1m-3-1v4h-1m-2 2a4 4 0 0 0 6 0"/>"#,
    ),
    (
        "monitor",
        r#"<rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8m-4-4v4"/>"#,
    ),
];

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = BRAND.iter().find(|(name, _)| *name == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        let name = path
            .strip_prefix("icons/")
            .and_then(|p| p.strip_suffix(".svg"));
        Ok(DRAWINGS.iter().find(|(key, _)| Some(*key) == name).map(|(_, body)| {
            Cow::Owned(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#).into_bytes())
        }))
    }
    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(DRAWINGS
            .iter()
            .map(|(name, _)| format!("icons/{name}.svg"))
            .chain(BRAND.iter().map(|(name, _)| (*name).to_string()))
            .filter(|p| p.starts_with(path))
            .map(Into::into)
            .collect())
    }
}
