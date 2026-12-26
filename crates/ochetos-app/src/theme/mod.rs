use gpui_kit::assets::{Assets as ComponentAssets, IconName, icon_assets};
use gpui_kit::component::{ActiveTheme, Icon, Theme, ThemeColor, ThemeMode};
use gpui_kit::{
    Anchor, App, AssetSource, Div, Hsla, Result, SharedString, Window, WindowAppearance, div,
    prelude::*, px, rgb,
};
use ochetos_core::l10n::AppLanguage;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

use crate::views::status_bar::STATUS_BAR_HEIGHT;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AppearanceMode {
    #[default]
    System,
    Light,
    Dark,
}

impl AppearanceMode {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];
}

icon_assets!(
    ExtraIcons,
    [
        ArrowDownToLine,
        ArrowUpDown,
        AudioLines,
        ZapOff,
        Bookmark,
        Cable,
        Code,
        Columns2,
        CornerDownLeft,
        Download,
        Hammer,
        Link,
        Package,
        Regex,
        RotateCcw,
        Send,
        Share,
        Trash,
        Unlink,
        Upload,
        Usb,
        Wrench,
    ]
);

/// Asset source combining `gpui-component`'s default icon bundle with Ochetos's extra Lucide icons.
#[derive(Clone, Copy, Debug, Default)]
pub struct OchetosAssets;

impl AssetSource for OchetosAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        ComponentAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = ComponentAssets.list(path)?;
        items.extend(ExtraIcons.list(path)?);
        Ok(items)
    }
}

#[derive(Clone, Copy, Debug)]
struct OchetosPalette {
    surface: u32,
    group: u32,
    canvas: u32,
    elevated: u32,
    popover: u32,
    border: u32,
    control_border: u32,
    ink: u32,
    secondary: u32,
    muted: u32,
    blue: u32,
    selected: u32,
    link: u32,
    red: u32,
    green: u32,
    orange: u32,
    yellow: u32,
    danger: u32,
    success: u32,
    warning: u32,
    magenta: u32,
    cyan: u32,
}

// Cross-platform sRGB defaults sampled from AppKit Aqua and Dark Aqua.
// Group fills approximate Settings. Status text uses contrast-adjusted hues
// separately from system colors for charts and highlights.
const LIGHT_PALETTE: OchetosPalette = OchetosPalette {
    surface: 0xFF_FF_FF,
    group: 0xF5_F5_F5,
    canvas: 0xF6_F6_F6,
    elevated: 0xE7_E7_E7,
    popover: 0xFA_FA_FA,
    border: 0xE5_E5_E5,
    control_border: 0xCC_CC_CC,
    ink: 0x27_27_27,
    secondary: 0x52_52_52,
    muted: 0x68_68_68,
    blue: 0x00_88_FF,
    selected: 0x00_64_E1,
    link: 0x00_68_DA,
    red: 0xFF_38_3C,
    green: 0x34_C7_59,
    orange: 0xFF_8D_28,
    yellow: 0xFF_CC_00,
    danger: 0xC4_27_2C,
    success: 0x19_72_38,
    warning: 0x99_50_00,
    magenta: 0x9A_25_9E,
    cyan: 0x00_6D_82,
};

const DARK_PALETTE: OchetosPalette = OchetosPalette {
    surface: 0x1E_1E_1E,
    group: 0x25_25_25,
    canvas: 0x28_28_28,
    elevated: 0x38_38_38,
    popover: 0x33_33_33,
    border: 0x39_39_39,
    control_border: 0x49_49_49,
    ink: 0xDD_DD_DD,
    secondary: 0xBF_BF_BF,
    muted: 0x9A_9A_9A,
    blue: 0x00_91_FF,
    selected: 0x00_59_D1,
    link: 0x41_9C_FF,
    red: 0xFF_42_45,
    green: 0x30_D1_58,
    orange: 0xFF_92_30,
    yellow: 0xFF_D6_00,
    danger: 0xFF_71_6E,
    success: 0x30_D1_58,
    warning: 0xFF_92_30,
    magenta: 0xEB_87_F8,
    cyan: 0x3C_D3_FE,
};

/// UI sizes at 100%. The window applies the user's text scale to one rem.
/// GPUI's small controls and menu items use 0.875 rem.
pub mod type_scale {
    use gpui_kit::{Rems, rems};

    pub const BASE_PX: f32 = 15.;
    pub const MONO_PX: f32 = 13.;

    pub const CAPTION: Rems = rems(12. / BASE_PX);
    pub const CONTROL: Rems = rems(0.875);
    pub const BODY: Rems = rems(14. / BASE_PX);
    pub const HEADING: Rems = rems(1.);
    pub const PAGE_TITLE: Rems = rems(17. / BASE_PX);
}

/// Search highlight shared by the console and terminal.
pub fn find_background(current: bool, cx: &App) -> Hsla {
    cx.theme().yellow.opacity(if current { 0.42 } else { 0.18 })
}

fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

fn build_theme_color(is_dark: bool) -> ThemeColor {
    let p = if is_dark { DARK_PALETTE } else { LIGHT_PALETTE };
    let mut c = if is_dark {
        *ThemeColor::dark()
    } else {
        *ThemeColor::light()
    };

    let surface = hex(p.surface);
    let canvas = hex(p.canvas);
    let elevated = hex(p.elevated);
    let border = hex(p.border);
    let control_border = hex(p.control_border);
    let ink = hex(p.ink);
    let secondary = hex(p.secondary);
    let muted = hex(p.muted);
    let primary = hex(p.blue);
    let selected = hex(p.selected);
    let danger = hex(p.danger);
    let success = hex(p.success);
    let warning = hex(p.warning);
    let info = hex(p.link);
    let white = hex(0xFF_FF_FF);

    let on_status = if is_dark { surface } else { white };

    c.background = surface;
    c.foreground = ink;
    c.border = border;
    c.input = control_border;
    c.ring = primary;
    c.caret = primary;
    c.selection = primary.opacity(0.24);
    c.drag_border = primary;
    c.drop_target = primary.opacity(0.14);

    c.sidebar = canvas;
    c.sidebar_foreground = ink;
    c.sidebar_border = border;
    c.sidebar_accent = canvas.blend(ink.opacity(0.14));
    c.sidebar_accent_foreground = ink;
    // Settings uses the control accent for navigation in both appearances.
    c.sidebar_primary = hex(0x00_7A_FF);
    c.sidebar_primary_foreground = white;

    c.title_bar = canvas;
    c.title_bar_border = border;
    c.status_bar = canvas;
    c.status_bar_border = border;

    // PopupMenu and Select add a hairline and shadow. An opaque fill keeps
    // console text and controls from showing through the menu.
    c.popover = hex(p.popover);
    c.popover_foreground = ink;
    c.group_box = hex(p.group);
    c.group_box_foreground = ink;

    c.secondary = canvas;
    c.secondary_foreground = secondary;
    c.secondary_hover = elevated;
    c.secondary_active = elevated;

    c.muted = canvas;
    c.muted_foreground = muted;
    c.accent = surface.blend(primary.opacity(0.12));
    c.accent_foreground = ink;

    c.list = surface;
    c.list_even = canvas;
    c.list_head = canvas;
    c.list_hover = c.accent;
    c.list_active = primary.opacity(0.14);
    c.list_active_border = primary;

    macro_rules! intent {
        ($base:ident, $fg:ident, $hover:ident, $active:ident => $col:expr, $on:expr) => {
            c.$base = $col;
            c.$fg = $on;
            c.$hover = $col.opacity(0.88);
            c.$active = $col.opacity(0.76);
        };
    }

    intent!(primary, primary_foreground, primary_hover, primary_active => primary, hex(0x00_00_00));
    intent!(danger, danger_foreground, danger_hover, danger_active => danger, on_status);
    intent!(success, success_foreground, success_hover, success_active => success, on_status);
    intent!(warning, warning_foreground, warning_hover, warning_active => warning, on_status);
    intent!(info, info_foreground, info_hover, info_active => info, on_status);

    c.button = surface;
    c.button_foreground = ink;
    c.button_hover = elevated;
    c.button_active = elevated;

    intent!(
        button_primary,
        button_primary_foreground,
        button_primary_hover,
        button_primary_active => selected, white
    );

    c.button_secondary = canvas;
    c.button_secondary_foreground = ink;
    c.button_secondary_hover = elevated;
    c.button_secondary_active = elevated;

    intent!(
        button_danger,
        button_danger_foreground,
        button_danger_hover,
        button_danger_active => danger, on_status
    );
    intent!(
        button_info,
        button_info_foreground,
        button_info_hover,
        button_info_active => info, on_status
    );
    intent!(
        button_success,
        button_success_foreground,
        button_success_hover,
        button_success_active => success, on_status
    );
    intent!(
        button_warning,
        button_warning_foreground,
        button_warning_hover,
        button_warning_active => warning, on_status
    );

    c.progress_bar = primary;
    c.slider_bar = primary;
    c.slider_thumb = white;
    c.switch = control_border;
    c.switch_thumb = white;

    c.tab_bar = surface;
    c.tab_bar_segmented = elevated;
    c.tab = surface.opacity(0.);
    c.tab_foreground = secondary;
    c.tab_active = surface;
    c.tab_active_foreground = ink;

    c.description_list_label = canvas;
    c.description_list_label_foreground = secondary;

    c.link = info;
    c.link_hover = info.opacity(0.85);
    c.link_active = info.opacity(0.72);

    c.scrollbar = surface.opacity(0.);
    c.scrollbar_thumb = control_border;
    c.scrollbar_thumb_hover = secondary;

    c.magenta = hex(p.magenta);
    c.cyan = hex(p.cyan);
    c.window_border = border;
    c.accordion = surface;
    c.skeleton = elevated;
    c.list_highlight_foreground = info;
    c.table = surface;
    c.table_even = canvas;
    c.table_head = canvas;
    c.table_head_foreground = secondary;
    c.table_foot = canvas;
    c.table_foot_foreground = secondary;
    c.table_hover = c.list_hover;
    c.table_active = c.list_active;
    c.table_active_border = primary;
    c.table_row_border = border;
    c.red = hex(p.red);
    c.green = hex(p.green);
    c.yellow = hex(p.yellow);
    c.blue = primary;
    c.chart_1 = primary;
    c.chart_2 = c.green;
    c.chart_3 = hex(p.orange);
    c.chart_4 = c.magenta;
    c.chart_5 = c.cyan;
    c.chart_bullish = c.green;
    c.chart_bearish = c.red;
    c.chart_grid = border;
    c.red_light = surface.blend(c.red.opacity(0.12));
    c.green_light = surface.blend(c.green.opacity(0.12));
    c.blue_light = surface.blend(c.blue.opacity(0.12));
    c.yellow_light = surface.blend(c.yellow.opacity(0.12));
    c.magenta_light = surface.blend(c.magenta.opacity(0.12));
    c.cyan_light = surface.blend(c.cyan.opacity(0.12));

    c
}

pub const fn ui_font_family() -> &'static str {
    #[cfg(target_os = "macos")]
    const FONT: &str = ".AppleSystemUIFont";
    #[cfg(target_os = "windows")]
    const FONT: &str = "Segoe UI";
    FONT
}

pub const fn mono_font_family() -> &'static str {
    #[cfg(target_os = "macos")]
    const FONT: &str = "Menlo";
    #[cfg(target_os = "windows")]
    const FONT: &str = "Consolas";
    FONT
}

pub fn sync_component_locale(lang: AppLanguage) {
    let locale = match lang.resolved_code() {
        "zh-Hans" => "zh-CN",
        _ => "en",
    };
    gpui_kit::component::set_locale(locale);
}

pub fn apply_theme(mode: AppearanceMode, scale: f32, window: Option<&mut Window>, cx: &mut App) {
    let is_dark = match mode {
        AppearanceMode::System => matches!(
            window
                .as_deref()
                .map_or_else(|| cx.window_appearance(), Window::appearance),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
        AppearanceMode::Light => false,
        AppearanceMode::Dark => true,
    };
    let target_mode = if is_dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    let clamped_scale = if scale.is_finite() && scale > 0. {
        scale.clamp(0.85, 1.35)
    } else {
        1.0
    };
    let font_size = px(type_scale::BASE_PX * clamped_scale);
    let mono_font_size = px(type_scale::MONO_PX * clamped_scale);

    if Theme::global(cx).mode != target_mode {
        Theme::change(target_mode, None, cx);
    }

    Theme::update(cx, |theme| {
        theme.colors = build_theme_color(is_dark);
        theme.font_family = ui_font_family().into();
        theme.mono_font_family = mono_font_family().into();
        theme.font_size = font_size;
        theme.mono_font_size = mono_font_size;
        theme.radius = px(5.);
        theme.radius_lg = px(8.);
        theme.shadow = false;
        theme.notification.placement = Anchor::BottomRight;
        theme.notification.margins.right = px(16.);
        theme.notification.margins.bottom = px(STATUS_BAR_HEIGHT + 16.);
    });

    if let Some(window) = window {
        window.set_rem_size(font_size);
    }
}

pub fn icon(name: IconName) -> Icon {
    Icon::new(name)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalloutKind {
    Neutral,
    Warning,
    Danger,
    Success,
}

pub fn inline_status_dot(color: Hsla) -> Div {
    div().size(px(7.)).rounded(px(4.)).bg(color)
}

#[cfg(test)]
mod tests {
    use super::OchetosAssets;
    use gpui_kit::AssetSource;
    use gpui_kit::assets::IconName;

    #[test]
    fn every_ochetos_icon_loads_from_assets() {
        let icons = [
            IconName::Info,
            IconName::TriangleAlert,
            IconName::CircleX,
            IconName::CircleCheck,
            IconName::Search,
            IconName::Copy,
            IconName::Share,
            IconName::Trash,
            IconName::Columns2,
            IconName::Square,
            IconName::Play,
            IconName::AudioLines,
            IconName::Hammer,
            IconName::Ellipsis,
            IconName::PanelLeft,
            IconName::PanelRight,
            IconName::ArrowUp,
            IconName::ArrowDown,
            IconName::Close,
            IconName::Cable,
            IconName::SquareTerminal,
            IconName::ExternalLink,
            IconName::RefreshCw,
            IconName::RotateCcw,
            IconName::ChevronsUpDown,
            IconName::Code,
            IconName::CornerDownLeft,
            IconName::Send,
            IconName::Link,
            IconName::Unlink,
            IconName::Upload,
            IconName::ArrowUpDown,
            IconName::Plus,
            IconName::FolderOpen,
            IconName::Usb,
            IconName::Package,
            IconName::FileText,
            IconName::Settings,
            IconName::ArrowDownToLine,
            IconName::Download,
            IconName::Loader,
            IconName::Check,
        ];
        for name in icons {
            let path = name.path();
            let loaded = OchetosAssets.load(&path).unwrap_or_else(|err| {
                panic!("Failed to load icon {name:?} ({path}): {err}");
            });
            assert!(
                loaded.is_some_and(|b| !b.is_empty()),
                "Icon {name:?} ({path}) returned empty bytes"
            );
        }
    }
}
