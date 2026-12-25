//! Design tokens: all components share the same rhythm, type scale and palette.
/// Shared material context. The current OS palette is dark; artwork selection
/// is kept here so a future light palette cannot diverge between launchers.
pub const COLOR_SCHEME: gen_app_contract::icons::ColorScheme =
    gen_app_contract::icons::ColorScheme::Dark;
pub const INK: u32 = 0xf2f3f5;
pub const SECONDARY: u32 = 0xb9bec5;
pub const MUTED: u32 = 0x8b919a;
pub const MINT: u32 = 0x8df3d0;
pub const LAVENDER: u32 = 0xc5b5ff;
pub const AMBER: u32 = 0xffd295;
pub const RED: u32 = 0xffa1ae;
pub const PANEL: u32 = 0x202226;
pub const DEEP: u32 = 0x101215;
// Application canvases have their own neutral depth, independent of wallpaper.
pub const WINDOW_TOP: u32 = 0x1d2025;
pub const WINDOW_BOTTOM: u32 = 0x111317;
pub const SURFACE_TOP: u32 = 0x32363b;
pub const SURFACE_BOTTOM: u32 = 0x272a30;
pub const TRANSITION_MS: u64 = 240;
pub const FRAME_MS: u64 = 16;
