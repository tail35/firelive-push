//! 应用外观主题：深色（默认）/ 浅色（中性灰白，对齐 WorkBuddy 视觉风格）。
//!
//! 设计要点：
//! - 全局原子状态保存当前主题，用本模块的 `rgb()` / `rgba()` 覆盖 `gpui::*` 的同名函数，
//!   使现有 6 个 UI 文件中约 300 处颜色调用零改动地按主题映射。
//! - 深色时严格返回原值（与 gpui::rgb / gpui::rgba 逐字节一致），保持既有画面不变。
//! - 浅色采用中性灰白体系（#ffffff 主区 / #f7f7f7 侧栏 / #ebebeb 边框 / #191919 文字 /
//!   #181818 主按钮），不含蓝色调；只对「主题常量」与「深色半透明叠加色」做映射，
//!   业务语义色（源圆点、红/蓝选中框、彩色按钮上的白字）保持原样，避免误伤。
//! - 预览区外围深色底（0x0a0a14）在浅色下保持不变：视频画面需要深色衬底，
//!   同时缩放角标等覆盖其上的文字改为固定白色。
//! - 组件库（gpui-component 的 Select / Input / Slider 等）通过 `Theme::change` 同步切换。

use gpui::{App, Rgba};
use std::sync::atomic::{AtomicU8, Ordering};

/// 0 = 深色（默认），1 = 浅色。
static APP_THEME: AtomicU8 = AtomicU8::new(0);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum AppTheme {
    #[default]
    Dark,
    Light,
}

impl AppTheme {
    pub fn from_code(code: u8) -> Self {
        if code == 1 { Self::Light } else { Self::Dark }
    }

    pub fn code(self) -> u8 {
        match self { Self::Dark => 0, Self::Light => 1 }
    }

    pub fn label(self) -> &'static str {
        match self { Self::Dark => "深色", Self::Light => "浅色" }
    }

    pub fn from_label(label: &str) -> Self {
        if label == "浅色" { Self::Light } else { Self::Dark }
    }
}

pub fn current_theme() -> AppTheme {
    AppTheme::from_code(APP_THEME.load(Ordering::Relaxed))
}

/// 仅更新进程内主题状态；调用方负责同步组件库主题与持久化。
pub fn set_theme(theme: AppTheme) {
    APP_THEME.store(theme.code(), Ordering::Relaxed);
}

/// 启动时应用持久化主题：同步全局状态 + gpui-component 主题。
pub fn apply_startup_theme(cx: &mut App) {
    let theme = AppTheme::from_code(super::config::load_theme());
    set_theme(theme);
    gpui_component::theme::Theme::change(theme_component_mode(theme), None, cx);
}

/// 应用主题切换：全局状态 + 组件库主题 + 持久化 + 刷新所有窗口。
pub fn apply_theme(theme: AppTheme, cx: &mut App) {
    set_theme(theme);
    super::config::save_theme(theme.code());
    gpui_component::theme::Theme::change(theme_component_mode(theme), None, cx);
    cx.refresh_windows();
}

fn theme_component_mode(theme: AppTheme) -> gpui_component::theme::ThemeMode {
    match theme {
        AppTheme::Dark => gpui_component::theme::ThemeMode::Dark,
        AppTheme::Light => gpui_component::theme::ThemeMode::Light,
    }
}

/// 深色主题常量值 → 浅色主题常量值（键为低 24 位 RGB）。
/// 浅色采用中性灰白（R=G=B），对齐 WorkBuddy 视觉风格；业务语义色不在此表。
const LIGHT_PALETTE: &[(u32, u32)] = &[
    (0x1a1a2e, 0xffffff), // BG_PRIMARY：主内容区纯白
    (0x16213e, 0xf7f7f7), // BG_SECONDARY：侧栏/标题栏中性浅灰
    (0x1e2a4a, 0xffffff), // BG_INPUT
    (0x3a4a6c, 0xebebeb), // BG_ACTIVE：选中态淡灰
    (0xe74c3c, 0xd93c2e), // BG_DANGER（白字仍可读）
    (0x2ecc71, 0x1e9e55), // BG_SUCCESS（白字仍可读）
    (0xf39c12, 0xd98308), // BG_WARNING
    (0x29b765, 0x1a8c4a), // BG_SUCCESS_HOVER
    (0x239a55, 0x15753d), // BG_SUCCESS_ACTIVE
    (0xd44637, 0xc33225), // BG_DANGER_HOVER
    (0xc0392b, 0xa7281e), // BG_DANGER_ACTIVE
    (0x16203a, 0xffffff), // BG_INPUT_ACTIVE
    (0xecf0f1, 0x191919), // TEXT_PRIMARY：中性近黑
    (0xbdc3c7, 0x6b6b6b), // TEXT_SECONDARY：中性灰
    (0x7f8c8d, 0x8a8a8a), // TEXT_MUTED：中性弱灰
    (0x2c3e6b, 0xebebeb), // BORDER：中性淡灰细线
    (0x3498db, 0x181818), // ACCENT：深炭黑主按钮/选中强调（白字 17.76:1）
    (0x5dade2, 0x2f2f2f), // ACCENT_HOVER
    (0x223152, 0xf2f2f2), // BG_HOVER
    (0x88b8ec, 0x181818), // SLIDER_BAR
    // 0x0a0a14（预览区外围深色底）刻意不映射：视频画面需要深色衬底，角标文字另设固定白色。
];

fn map_light_rgb(rgb24: u32) -> u32 {
    LIGHT_PALETTE.iter().find(|&&(dark, _)| dark == rgb24)
        .map(|&(_, light)| light)
        .unwrap_or(rgb24)
}

/// 浅色下的 rgba 叠加色转换：白色半透明 → 中性近黑半透明，黑色半透明 → 白色半透明。
fn map_light_rgba(v: u32) -> u32 {
    let rgb24 = v >> 8;
    let a = v & 0xff;
    let mapped = match rgb24 {
        0xffffff if a != 0xff => 0x191919, // 标题栏/状态栏半透明白字与边框 → 中性深色
        0x000000 if a != 0x00 => 0xffffff, // 半透明黑色遮罩/高亮 → 白色
        _ => map_light_rgb(rgb24),
    };
    (mapped << 8) | a
}

/// 与 `gpui::rgb` 同签名，按当前主题返回颜色。
pub fn rgb(hex: u32) -> Rgba {
    let v = if current_theme() == AppTheme::Light {
        map_light_rgb(hex & 0x00ff_ffff)
    } else {
        hex
    };
    gpui::rgb(v)
}

/// 与 `gpui::rgba` 同签名，按当前主题返回颜色。
pub fn rgba(hex: u32) -> Rgba {
    let v = if current_theme() == AppTheme::Light {
        map_light_rgba(hex)
    } else {
        hex
    };
    gpui::rgba(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// 全局主题状态需串行测试，避免并行用例互相污染。
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn dark_theme_matches_gpui_original() {
        let _g = TEST_LOCK.lock().unwrap();
        set_theme(AppTheme::Dark);
        assert_eq!(rgb(0x1a1a2e), gpui::rgb(0x1a1a2e));
        assert_eq!(rgba(0xffffff8c), gpui::rgba(0xffffff8c));
        assert_eq!(rgba(0x00000000), gpui::rgba(0x00000000));
    }

    #[test]
    fn light_theme_maps_palette_colors() {
        let _g = TEST_LOCK.lock().unwrap();
        set_theme(AppTheme::Light);
        assert_eq!(rgb(0x1a1a2e), gpui::rgb(0xffffff));
        assert_eq!(rgb(0x16213e), gpui::rgb(0xf7f7f7));
        assert_eq!(rgb(0x3498db), gpui::rgb(0x181818));
        assert_eq!(rgb(0xecf0f1), gpui::rgb(0x191919));
        assert_eq!(rgb(0x2c3e6b), gpui::rgb(0xebebeb));
        // 预览区外围深色底保持不变，业务语义色（源圆点）不映射
        assert_eq!(rgb(0x0a0a14), gpui::rgb(0x0a0a14));
        assert_eq!(rgb(0x2980b9), gpui::rgb(0x2980b9));
        set_theme(AppTheme::Dark);
    }

    #[test]
    fn light_theme_preserves_alpha_and_inverts_overlays() {
        let _g = TEST_LOCK.lock().unwrap();
        set_theme(AppTheme::Light);
        assert_eq!(rgba(0xffffff8c), gpui::rgba(0x1919198c));
        assert_eq!(rgba(0x00000026), gpui::rgba(0xffffff26));
        assert_eq!(rgba(0x00000000), gpui::rgba(0x00000000));
        assert_eq!(rgba(0x0a0a14cc), gpui::rgba(0x0a0a14cc));
        set_theme(AppTheme::Dark);
    }

    #[test]
    fn theme_code_and_label_roundtrip() {
        for t in [AppTheme::Dark, AppTheme::Light] {
            assert_eq!(AppTheme::from_code(t.code()), t);
            assert_eq!(AppTheme::from_label(t.label()), t);
        }
    }

    #[test]
    fn simulated_click_appearance_tab_style_and_save() {
        let _g = TEST_LOCK.lock().unwrap();
        use super::super::dialogs::{APPEARANCE_TAB, THEME_STYLE_OPTIONS};

        // 左侧列表首项即「外观」，样式下拉框仅「深色」「浅色」两项
        assert_eq!(APPEARANCE_TAB, 7, "外观项 tab 索引固定为 7，不扰动其它菜单");
        assert_eq!(THEME_STYLE_OPTIONS, &["深色", "浅色"]);

        set_theme(AppTheme::Dark);
        let mut tab = 0usize;
        let mut selected = THEME_STYLE_OPTIONS[0];

        // ① 打开设置 → 点左侧首项「外观」
        tab = APPEARANCE_TAB;
        // ② 点「样式」下拉框 → 选「浅色」
        selected = THEME_STYLE_OPTIONS[1];
        // ③ 点「保存」→ 应用新主题
        let saved = AppTheme::from_label(selected);
        set_theme(saved);
        assert_eq!(tab, APPEARANCE_TAB);
        assert_eq!(saved, AppTheme::Light);
        assert_eq!(rgb(0x1a1a2e), gpui::rgb(0xffffff), "浅色下主背景应为白色");

        // ④ 重开设置对话框：下拉框按 current_theme 回显「浅色」
        let reopened_idx = if current_theme() == AppTheme::Light { 1 } else { 0 };
        assert_eq!(THEME_STYLE_OPTIONS[reopened_idx], "浅色");

        // ⑤ 切回「深色」保存
        set_theme(AppTheme::from_label(THEME_STYLE_OPTIONS[0]));
        assert_eq!(current_theme(), AppTheme::Dark);
        assert_eq!(rgb(0x1a1a2e), gpui::rgb(0x1a1a2e));
    }
}
