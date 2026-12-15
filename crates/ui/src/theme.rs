use gpui::{App, Hsla, Pixels, px};
use gpui_component::ThemeColor;

pub const APP_FONT_FAMILY: &str = ".SystemUIFont";
#[cfg(target_os = "macos")]
pub const APP_MONO_FONT_FAMILY: &str = "Menlo";
#[cfg(target_os = "windows")]
pub const APP_MONO_FONT_FAMILY: &str = "Consolas";
#[cfg(target_family = "wasm")]
pub const APP_MONO_FONT_FAMILY: &str = "JetBrains Mono";
#[cfg(not(any(target_os = "macos", target_os = "windows", target_family = "wasm")))]
pub const APP_MONO_FONT_FAMILY: &str = "DejaVu Sans Mono";
pub const APP_TEXT_SIZE: Pixels = px(14.0);
/// Relative line height shared by body text and control labels, 21 px at 14 px text.
pub const APP_TEXT_LINE_HEIGHT: f32 = 1.5;
pub const ACCOUNT_LABEL_TEXT_SIZE: Pixels = px(20.0);
pub const ACCOUNT_ADDRESS_TEXT_SIZE: Pixels = px(13.0);
pub const ASSET_SYMBOL_TEXT_SIZE: Pixels = px(16.0);
pub const BALANCE_TEXT_SIZE: Pixels = px(18.0);
/// The leading amount of an amount panel, such as a swap's Sell and Buy amounts.
pub const AMOUNT_PANEL_TEXT_SIZE: Pixels = px(28.0);
/// Left-region icons of the desktop status bar; fits the 24px small button inside the 32px bar.
pub const STATUS_BAR_ICON_SIZE: Pixels = px(22.0);
pub const APP_TEXT_COLOR: u32 = TEXT;

pub const BACKGROUND: u32 = 0x3f3f3f;
pub const SURFACE: u32 = 0x383838;
pub const SETTINGS_INPUT_SURFACE: u32 = 0x3c3c3c;
pub const SURFACE_ELEVATED: u32 = 0x444444;
pub const SURFACE_ELEVATED_ALT: u32 = 0x4a4a4a;
pub const SURFACE_HOVER: u32 = 0x4f4f4f;
pub const SURFACE_HOVER_SUBTLE: u32 = 0x464646;
pub const POPOVER_BG: u32 = 0x383838;

pub const BORDER: u32 = 0x5f5f5f;
pub const BORDER_SUBTLE: u32 = 0x4f4f4f;
pub const BORDER_STRONG: u32 = 0x6f6f6f;

pub const TEXT: u32 = 0xdcdccc;
pub const TEXT_MUTED: u32 = 0xa8a89a;
pub const TEXT_SUBTLE: u32 = 0x7f7f6f;
pub const TEXT_PLACEHOLDER: u32 = TEXT_SUBTLE;

pub const PRIMARY: u32 = 0x8cd0d3;
pub const ACCENT_BLUE: u32 = 0x8cd0d3;
pub const INFO: u32 = 0x93e0e3;
pub const SUCCESS: u32 = 0x7f9f7f;
pub const PRESENCE_ONLINE: u32 = 0x4ade80;
pub const WARNING: u32 = 0xf0dfaf;
pub const WARNING_STRONG: u32 = 0xdfaf8f;
pub const WARNING_BG: u32 = 0x4f4632;
pub const DANGER: u32 = 0xcc9393;
pub const DANGER_BG: u32 = 0x4f2f2f;
pub const PURPLE: u32 = 0xdc8cc3;
pub const TEAL: u32 = 0x8cd0d3;
pub const BLUE: u32 = 0x94bff3;
pub const OLIVE: u32 = 0xbfcf9f;

pub const SPENT_ROW_BG: u32 = 0x464646;
pub const SPENT_TEXT: u32 = TEXT_MUTED;
pub const PRIMARY_FOREGROUND: u32 = 0x2b2b2b;
pub const SELECTED_SURFACE: u32 = 0x2f5f5f;
/// Zenburn bg-08: a selected list row recesses one step below the page.
pub const SELECTED_ROW_SURFACE: u32 = 0x303030;

const PRIMARY_ACTIVE: u32 = PRIMARY;
const PRIMARY_HOVER: u32 = 0x93e0e3;
const OVERLAY: u32 = 0x202020;

pub fn apply_zenburn_component_theme(cx: &mut App) {
    gpui_component::Theme::change(gpui_component::ThemeMode::Dark, None, cx);

    let theme = gpui_component::Theme::global_mut(cx);
    theme.shadow = false;
    theme.focus_ring = false;

    let colors = &mut theme.colors;
    apply_surface_colors(colors);
    apply_action_colors(colors);
    apply_component_colors(colors);
    apply_chart_and_hue_colors(colors);
    apply_button_colors(colors);

    // Components paint token backgrounds; Base also owns scrollbar and resize styles.
    theme.tokens = theme.colors.into();
    gpui_component::Theme::sync_base(cx);
}

fn rgb(value: u32) -> Hsla {
    gpui::rgb(value).into()
}

fn apply_surface_colors(colors: &mut ThemeColor) {
    colors.accent = rgb(SURFACE_HOVER);
    colors.accent_foreground = rgb(TEXT);
    colors.background = rgb(SURFACE);
    colors.border = rgb(BORDER);
    colors.caret = rgb(TEXT);
    colors.drag_border = rgb(PRIMARY);
    colors.drop_target = rgb(SELECTED_SURFACE);
    colors.foreground = rgb(TEXT);
    colors.input = rgb(BORDER);
    colors.muted = rgb(SURFACE_HOVER_SUBTLE);
    colors.muted_foreground = rgb(TEXT_PLACEHOLDER);
    colors.popover = rgb(POPOVER_BG);
    colors.popover_foreground = rgb(TEXT);
    colors.ring = rgb(PRIMARY);
    colors.selection = rgb(SELECTED_SURFACE).alpha(0.45);
    colors.overlay = rgb(OVERLAY).alpha(0.95);
    colors.window_border = rgb(BORDER);
}

fn apply_action_colors(colors: &mut ThemeColor) {
    colors.danger = rgb(DANGER);
    colors.danger_active = rgb(DANGER_BG);
    colors.danger_foreground = rgb(PRIMARY_FOREGROUND);
    colors.danger_hover = rgb(0xdca3a3);
    colors.info = rgb(INFO);
    colors.info_active = rgb(PRIMARY_ACTIVE);
    colors.info_foreground = rgb(PRIMARY_FOREGROUND);
    colors.info_hover = rgb(PRIMARY_HOVER);
    colors.link = rgb(PRIMARY);
    colors.link_active = rgb(INFO);
    colors.link_hover = rgb(PRIMARY_HOVER);
    colors.primary = rgb(PRIMARY);
    colors.primary_active = rgb(PRIMARY_ACTIVE);
    colors.primary_foreground = rgb(PRIMARY_FOREGROUND);
    colors.primary_hover = rgb(PRIMARY_HOVER);
    colors.secondary = rgb(SURFACE_ELEVATED);
    colors.secondary_active = rgb(SURFACE_ELEVATED_ALT);
    colors.secondary_foreground = rgb(TEXT);
    colors.secondary_hover = rgb(SURFACE_HOVER);
    colors.success = rgb(SUCCESS);
    colors.success_foreground = rgb(PRIMARY_FOREGROUND);
    colors.success_hover = rgb(0x8fb28f);
    colors.success_active = rgb(0x5f7f5f);
    colors.warning = rgb(WARNING);
    colors.warning_active = rgb(0xccb98f);
    colors.warning_hover = rgb(0xffefbf);
    colors.warning_foreground = rgb(PRIMARY_FOREGROUND);
}

fn apply_component_colors(colors: &mut ThemeColor) {
    colors.accordion = rgb(SURFACE);
    colors.group_box = rgb(SURFACE_ELEVATED);
    colors.group_box_foreground = rgb(TEXT);
    colors.description_list_label = rgb(SURFACE_HOVER_SUBTLE);
    colors.description_list_label_foreground = rgb(TEXT_MUTED);
    colors.list = rgb(BACKGROUND);
    colors.list_active = rgb(SURFACE_HOVER).alpha(0.2);
    colors.list_active_border = rgb(PRIMARY);
    colors.list_even = rgb(SURFACE);
    colors.list_head = rgb(SURFACE_ELEVATED);
    colors.list_hover = rgb(SURFACE_HOVER_SUBTLE);
    colors.progress_bar = rgb(PRIMARY);
    colors.scrollbar = rgb(SURFACE).alpha(0.0);
    colors.scrollbar_thumb = rgb(BORDER);
    colors.scrollbar_thumb_hover = rgb(BORDER_STRONG);
    colors.sidebar = rgb(SURFACE);
    colors.sidebar_accent = rgb(SURFACE_HOVER);
    colors.sidebar_accent_foreground = rgb(TEXT);
    colors.sidebar_border = rgb(BORDER_SUBTLE);
    colors.sidebar_foreground = rgb(TEXT_MUTED);
    colors.sidebar_primary = rgb(PRIMARY);
    colors.sidebar_primary_foreground = rgb(PRIMARY_FOREGROUND);
    colors.skeleton = rgb(SURFACE_HOVER_SUBTLE);
    colors.slider_bar = rgb(SURFACE_HOVER);
    colors.slider_thumb = rgb(TEXT_MUTED);
    colors.switch = rgb(SURFACE_HOVER);
    colors.switch_thumb = rgb(SURFACE);
    colors.tab = rgb(SURFACE);
    colors.tab_active = rgb(SURFACE_ELEVATED);
    colors.tab_active_foreground = rgb(TEXT);
    colors.tab_bar = rgb(SURFACE);
    colors.tab_bar_segmented = rgb(BACKGROUND);
    colors.tab_foreground = rgb(TEXT_MUTED);
    colors.table = rgb(BACKGROUND);
    colors.table_active = rgb(SURFACE_HOVER).alpha(0.2);
    colors.table_active_border = rgb(PRIMARY);
    colors.table_even = rgb(SURFACE);
    colors.table_head = rgb(SURFACE_ELEVATED);
    colors.table_head_foreground = rgb(WARNING);
    colors.table_hover = rgb(SURFACE_HOVER_SUBTLE);
    colors.table_row_border = rgb(BORDER_SUBTLE);
    colors.title_bar = rgb(SURFACE);
    colors.title_bar_border = rgb(BORDER_SUBTLE);
}

fn apply_chart_and_hue_colors(colors: &mut ThemeColor) {
    colors.chart_1 = rgb(PRIMARY);
    colors.chart_2 = rgb(SUCCESS);
    colors.chart_3 = rgb(WARNING);
    colors.chart_4 = rgb(DANGER);
    colors.chart_5 = rgb(PURPLE);
    colors.chart_bullish = rgb(SUCCESS);
    colors.chart_bearish = rgb(DANGER);

    colors.red = rgb(DANGER);
    colors.red_light = rgb(0xdca3a3);
    colors.green = rgb(SUCCESS);
    colors.green_light = rgb(0x9fc59f);
    colors.blue = rgb(0x8cd0d3);
    colors.blue_light = rgb(INFO);
    colors.yellow = rgb(WARNING_STRONG);
    colors.yellow_light = rgb(WARNING);
    colors.magenta = rgb(PURPLE);
    colors.magenta_light = rgb(0xec93d3);
    colors.cyan = rgb(PRIMARY);
    colors.cyan_light = rgb(INFO);
}

/// Copies the action colors, so it must run after [`apply_action_colors`].
const fn apply_button_colors(colors: &mut ThemeColor) {
    // Buttons now have independent colors instead of inheriting the generic palette.
    colors.button = colors.secondary;
    colors.button_active = colors.secondary_active;
    colors.button_foreground = colors.secondary_foreground;
    colors.button_hover = colors.secondary_hover;
    colors.button_primary = colors.primary;
    colors.button_primary_active = colors.primary_active;
    colors.button_primary_foreground = colors.primary_foreground;
    colors.button_primary_hover = colors.primary_hover;
    colors.button_secondary = colors.secondary;
    colors.button_secondary_active = colors.secondary_active;
    colors.button_secondary_foreground = colors.secondary_foreground;
    colors.button_secondary_hover = colors.secondary_hover;
    colors.button_danger = colors.danger;
    colors.button_danger_active = colors.danger_active;
    colors.button_danger_foreground = colors.danger_foreground;
    colors.button_danger_hover = colors.danger_hover;
    colors.button_info = colors.info;
    colors.button_info_active = colors.info_active;
    colors.button_info_foreground = colors.info_foreground;
    colors.button_info_hover = colors.info_hover;
    colors.button_success = colors.success;
    colors.button_success_active = colors.success_active;
    colors.button_success_foreground = colors.success_foreground;
    colors.button_success_hover = colors.success_hover;
    colors.button_warning = colors.warning;
    colors.button_warning_active = colors.warning_active;
    colors.button_warning_foreground = colors.warning_foreground;
    colors.button_warning_hover = colors.warning_hover;
}
