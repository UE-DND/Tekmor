use gpui_kit::assets::{Assets as ComponentAssets, IconName, icon_assets};
use gpui_kit::component::{ActiveTheme, Icon, Theme, ThemeColor, ThemeMode};
use gpui_kit::{
    Anchor, App, AssetSource, Div, FontWeight, Hsla, Result, SharedString, Window,
    WindowAppearance, div, prelude::*, px, rgb, rgba,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use tekmor_core::l10n::AppLanguage;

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

/// Asset source combining `gpui-component`'s default icon bundle with Tekmor's extra Lucide icons.
#[derive(Clone, Copy, Debug, Default)]
pub struct TekmorAssets;

impl AssetSource for TekmorAssets {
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
pub struct TekmorPalette {
    pub canvas: u32,
    pub surface: u32,
    pub elevated: u32,
    pub popover: u32,
    pub highlight: u32,
    pub border: u32,
    pub control_border: u32,
    pub ink: u32,
    pub secondary: u32,
    pub muted: u32,
    pub primary: u32,
    pub on_primary: u32,
    pub danger: u32,
    pub success: u32,
    pub success_bg: u32,
    pub warning: u32,
    pub warning_bg: u32,
    pub info: u32,
    pub magenta: u32,
    pub cyan: u32,
}

pub const LIGHT_PALETTE: TekmorPalette = TekmorPalette {
    canvas: 0xF3_F3_F5,
    surface: 0xFF_FF_FF,
    elevated: 0xE8_E8_EC,
    popover: 0xF1_F3_F7,
    highlight: 0xDA_E5_F5,
    border: 0xE4_E4_E7,
    control_border: 0xD4_D4_D8,
    ink: 0x18_18_1B,
    secondary: 0x52_52_5B,
    muted: 0x71_71_7A,
    primary: 0x00_6D_D9,
    on_primary: 0xFF_FF_FF,
    danger: 0xDC_26_26,
    success: 0x16_A3_4A,
    success_bg: 0xDC_FC_E7,
    warning: 0xD9_77_06,
    warning_bg: 0xFE_F3_C7,
    info: 0x00_6D_D9,
    magenta: 0x93_33_EA,
    cyan: 0x0D_94_88,
};

pub const DARK_PALETTE: TekmorPalette = TekmorPalette {
    canvas: 0x27_27_28,
    surface: 0x23_23_23,
    elevated: 0x38_38_3C,
    popover: 0x40_40_43,
    highlight: 0x55_59_62,
    border: 0x3B_3B_3E,
    control_border: 0x48_48_4A,
    ink: 0xEB_EB_ED,
    secondary: 0xB3_BB_C8,
    muted: 0x9D_9D_A2,
    primary: 0x54_AD_FF,
    on_primary: 0x18_18_1B,
    danger: 0xEF_44_44,
    success: 0x22_C5_5E,
    success_bg: 0x14_33_20,
    warning: 0xF5_9E_0B,
    warning_bg: 0x42_2B_0D,
    info: 0x29_9D_FF,
    magenta: 0xC0_84_FC,
    cyan: 0x2D_D4_BF,
};

pub const FIND_HIGHLIGHT: u32 = 0xF5_9E_0B_44;
pub const FIND_CURRENT: u32 = 0xF5_9E_0B_99;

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

pub fn palette(cx: &App) -> TekmorPalette {
    if cx.theme().is_dark() {
        DARK_PALETTE
    } else {
        LIGHT_PALETTE
    }
}

pub fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

pub fn hexa(value: u32) -> Hsla {
    rgba(value).into()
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
    let primary = hex(p.primary);
    let on_primary = hex(p.on_primary);
    let danger = hex(p.danger);
    let success = hex(p.success);
    let warning = hex(p.warning);
    let info = hex(p.info);
    let white = hex(0xFF_FF_FF);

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
    c.sidebar_accent = if is_dark { hex(0x44_44_45) } else { elevated };
    c.sidebar_accent_foreground = ink;
    c.sidebar_primary = hex(0x00_78_EF);
    c.sidebar_primary_foreground = white;

    c.title_bar = canvas;
    c.title_bar_border = border;
    c.status_bar = canvas;
    c.status_bar_border = border;

    // PopupMenu and Select add a hairline and shadow. An opaque fill keeps
    // console text and controls from showing through the menu.
    c.popover = hex(p.popover);
    c.popover_foreground = ink;
    c.group_box = canvas;
    c.group_box_foreground = ink;

    c.secondary = canvas;
    c.secondary_foreground = secondary;
    c.secondary_hover = elevated;
    c.secondary_active = elevated;

    c.muted = canvas;
    c.muted_foreground = muted;
    c.accent = hex(p.highlight);
    c.accent_foreground = ink;

    c.list = surface;
    c.list_even = canvas;
    c.list_head = canvas;
    c.list_hover = hex(p.highlight);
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

    intent!(primary, primary_foreground, primary_hover, primary_active => primary, on_primary);
    intent!(danger, danger_foreground, danger_hover, danger_active => danger, white);
    intent!(success, success_foreground, success_hover, success_active => success, white);
    intent!(warning, warning_foreground, warning_hover, warning_active => warning, white);
    intent!(info, info_foreground, info_hover, info_active => info, white);

    c.button = surface;
    c.button_foreground = ink;
    c.button_hover = elevated;
    c.button_active = elevated;

    intent!(
        button_primary,
        button_primary_foreground,
        button_primary_hover,
        button_primary_active => primary, on_primary
    );

    c.button_secondary = canvas;
    c.button_secondary_foreground = ink;
    c.button_secondary_hover = elevated;
    c.button_secondary_active = elevated;

    intent!(
        button_danger,
        button_danger_foreground,
        button_danger_hover,
        button_danger_active => danger, white
    );
    intent!(
        button_info,
        button_info_foreground,
        button_info_hover,
        button_info_active => info, white
    );
    intent!(
        button_success,
        button_success_foreground,
        button_success_hover,
        button_success_active => success, white
    );
    intent!(
        button_warning,
        button_warning_foreground,
        button_warning_hover,
        button_warning_active => warning, white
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

    c.link = primary;
    c.link_hover = primary.opacity(0.85);
    c.link_active = primary.opacity(0.72);

    c.scrollbar = surface.opacity(0.);
    c.scrollbar_thumb = control_border;
    c.scrollbar_thumb_hover = secondary;

    c.magenta = hex(p.magenta);
    c.cyan = hex(p.cyan);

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

pub fn flat_section_header(title: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .px(px(10.))
        .py(px(4.))
        .text_size(type_scale::CONTROL)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(title.into())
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
    use super::{AppearanceMode, DARK_PALETTE, LIGHT_PALETTE, TekmorAssets, apply_theme, hex};
    use gpui_kit::assets::IconName;
    use gpui_kit::component::ActiveTheme;
    use gpui_kit::{Anchor, AssetSource, TestAppContext, px};

    #[test]
    fn every_tekmor_icon_loads_from_assets() {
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
            let loaded = TekmorAssets.load(&path).unwrap_or_else(|err| {
                panic!("Failed to load icon {name:?} ({path}): {err}");
            });
            assert!(
                loaded.is_some_and(|b| !b.is_empty()),
                "Icon {name:?} ({path}) returned empty bytes"
            );
        }
    }

    #[gpui_kit::test]
    #[expect(
        clippy::needless_pass_by_ref_mut,
        reason = "required by #[gpui_kit::test]"
    )]
    fn tekmor_theme_projects_palette_and_scale(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            apply_theme(AppearanceMode::Light, 1.1, None, cx);
            let light = cx.theme();
            assert!(!light.is_dark());
            assert_eq!(light.background, hex(LIGHT_PALETTE.surface));
            assert_eq!(light.popover, hex(LIGHT_PALETTE.popover));
            assert_ne!(light.popover, light.background);
            assert_ne!(light.popover, light.sidebar);
            assert_ne!(light.popover, light.accent);
            assert_eq!(light.primary, hex(LIGHT_PALETTE.primary));
            assert_eq!(light.radius, px(5.));
            assert_eq!(light.font_size, px(15. * 1.1));
            assert_eq!(light.notification.placement, Anchor::BottomRight);
            assert_eq!(light.notification.margins.right, px(16.));
            assert_eq!(light.notification.margins.bottom, px(46.));

            apply_theme(AppearanceMode::Dark, 1.0, None, cx);
            let dark = cx.theme();
            assert!(dark.is_dark());
            assert_eq!(dark.background, hex(DARK_PALETTE.surface));
            assert_eq!(dark.popover, hex(DARK_PALETTE.popover));
            assert_ne!(dark.popover, dark.background);
            assert_ne!(dark.popover, dark.sidebar);
            assert_ne!(dark.popover, dark.accent);
            assert_eq!(dark.primary, hex(DARK_PALETTE.primary));
            assert_eq!(dark.font_size, px(15.));
            assert_eq!(dark.notification.placement, Anchor::BottomRight);
            assert_eq!(dark.notification.margins.right, px(16.));
            assert_eq!(dark.notification.margins.bottom, px(46.));
        });
    }
}
