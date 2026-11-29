//! Regenerates src/bindings.rs from the headers inside the pinned archive; see README.md. Only
//! what the wrapper calls is generated.

#[allow(dead_code)]
#[path = "../build/archive.rs"]
mod archive;

use std::path::{Path, PathBuf};

const FUNCTIONS: &[&str] = &[
    "ghostty_cell_get",
    "ghostty_color_palette_default",
    "ghostty_focus_encode",
    "ghostty_formatter_(format_alloc|free|set|terminal_new)",
    "ghostty_free",
    "ghostty_grid_ref_hyperlink_uri",
    "ghostty_key_encoder_(encode|free|new|set_from_terminal)",
    "ghostty_key_event_(free|new|set_.*)",
    "ghostty_mouse_encoder_(encode|free|new|set|set_from_terminal)",
    "ghostty_mouse_event_(clear_button|free|new|set_.*)",
    "ghostty_paste_(encode|is_safe)",
    "ghostty_render_state_(free|get|new|update|clean)",
    "ghostty_render_state_row_(get|cells_free|cells_get|cells_new|cells_next)",
    "ghostty_render_state_row_iterator_(free|new|next)",
    "ghostty_row_get",
    "ghostty_selection_gesture_(event|event_free|event_new|event_set|free|get|new|reset)",
    "ghostty_terminal_(free|get|grid_ref|new|resize|scroll_viewport|select_all|set|vt_write)",
    "ghostty_version",
];
const TYPES: &[&str] = &[
    "GhosttyColorRgb",
    "GhosttyMouseEncoderSize",
    "GhosttyMouseShape",
    "GhosttyRenderState(Cursor|Colors|Dirty|RowSelection)",
    "GhosttyCellWide",
    "GhosttyPoint",
    "GhosttySelectionGestureGeometry",
    "GhosttySgrUnderline",
    "GhosttyStyle(ColorTag)?",
    "GhosttySurfacePosition",
    "GhosttyCodepointBuffer",
    "GhosttyCursorStyle",
    "GhosttyFormatterFormat",
    "GhosttyTerminal(MemoryUsage|ModeConfig|Scrollbar|Screen|WritePtyFn)",
    "GhosttySelectionGestureAutoscroll",
];

fn main() {
    let out = std::env::temp_dir().join(format!("ghostty-vt-headers-{}", std::process::id()));
    std::fs::create_dir_all(&out).expect("a temporary folder");
    let result = generate(&out);
    std::fs::remove_dir_all(&out).expect("the temporary folder is removed");
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn generate(out: &Path) -> Result<(), String> {
    let directory = std::env::var_os(archive::DIRECTORY_VARIABLE).map(PathBuf::from);
    let file = archive::obtain(directory.as_deref(), out, archive::download)?;
    let headers = archive::unpack_headers(&file, out)?;
    let mut builder = bindgen::Builder::default()
        .header(headers.join("ghostty/vt.h").display().to_string())
        .clang_arg(format!("-I{}", headers.display()))
        .raw_line(format!("// From the headers in {}", archive::FILE_NAME))
        .raw_line(format!("// SHA-256 {}", archive::SHA256))
        .raw_line("// Regenerate it as README.md says; do not edit it.")
        .prepend_enum_name(false)
        .generate_comments(false)
        .derive_default(false);
    for function in FUNCTIONS {
        builder = builder.allowlist_function(function);
    }
    for name in TYPES {
        builder = builder.allowlist_type(name);
    }
    // Result codes are an anonymous enum.
    let bindings = builder
        .allowlist_var("GHOSTTY_(SUCCESS|OUT_OF_MEMORY|OUT_OF_SPACE|NO_VALUE|STYLE_.*|MODS_.*)")
        .generate()
        .map_err(|error| error.to_string())?;
    let to = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/bindings.rs");
    bindings
        .write_to_file(to)
        .map_err(|error| error.to_string())
}
