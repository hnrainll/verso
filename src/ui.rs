//! Shared design tokens for GPUI and the embedded WebView.
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants};
use gpui_kit::*;

pub const BACKGROUND: u32 = 0xffffff;
pub const SECONDARY: u32 = 0xf7f7f7;
pub const HOVER: u32 = 0xf5f5f5;
pub const SELECTED: u32 = 0xefefef;
pub const BORDER: u32 = 0xe5e5e5;
pub const TEXT: u32 = 0x202020;
pub const MUTED: u32 = 0x737373;
pub const FAINT: u32 = 0xa3a3a3;
pub const ACTION: u32 = 0x262626;
pub const TITLE: f32 = 24.;
pub const BODY: f32 = 13.;
pub const SMALL: f32 = 12.;
pub const CONTROL: f32 = 32.;
pub const TOOLBAR: f32 = 50.;
pub const RADIUS: f32 = 8.;

pub fn init(cx: &mut App) {
    use gpui_kit::component::Theme;
    let theme = Theme::global_mut(cx);
    theme.colors.background = rgb(BACKGROUND).into();
    theme.colors.foreground = rgb(TEXT).into();
    theme.colors.border = rgb(BORDER).into();
    theme.colors.accent = rgb(SELECTED).into();
    theme.colors.accent_foreground = rgb(TEXT).into();
    theme.colors.popover = rgb(BACKGROUND).into();
    theme.colors.popover_foreground = rgb(TEXT).into();
    theme.colors.muted_foreground = rgb(MUTED).into();
    theme.colors.ring = rgb(MUTED).into();
    theme.tokens.accent = Hsla::from(rgb(SELECTED)).into();
    Theme::sync_base(cx);
}

pub fn button(id: impl Into<ElementId>, label: &str, cx: &App) -> Button {
    Button::new(id)
        .label(label.to_owned())
        .h(px(CONTROL))
        .rounded(px(RADIUS))
        .custom(
            ButtonCustomVariant::new(cx)
                .color(rgb(ACTION).into())
                .foreground(rgb(BACKGROUND).into())
                .hover(rgb(TEXT).into())
                .active(rgb(MUTED).into()),
        )
}

pub fn icon_button(id: impl Into<ElementId>, icon: IconName, tooltip: &str, cx: &App) -> Button {
    Button::new(id)
        .icon(icon)
        .tooltip(tooltip.to_owned())
        .size(px(CONTROL))
        .rounded(px(RADIUS))
        .custom(
            ButtonCustomVariant::new(cx)
                .foreground(rgb(TEXT).into())
                .hover(rgb(HOVER).into())
                .active(rgb(SELECTED).into()),
        )
}

pub fn css_tokens() -> String {
    format!(
        ":root{{--ui-bg:#{BACKGROUND:06x};--ui-secondary:#{SECONDARY:06x};--ui-hover:#{HOVER:06x};--ui-selected:#{SELECTED:06x};--ui-border:#{BORDER:06x};--ui-text:#{TEXT:06x};--ui-muted:#{MUTED:06x};--ui-faint:#{FAINT:06x};--ui-action:#{ACTION:06x};--ui-on-action:#{BACKGROUND:06x};--ui-reader-ink:#{ACTION:06x};--ui-title:{TITLE}px;--ui-section:15px;--ui-body:{BODY}px;--ui-small:{SMALL}px;--ui-icon:18px;--ui-control:{CONTROL}px;--ui-radius:{RADIUS}px;--ui-radius-sm:6px;--ui-radius-popover:12px;--ui-toolbar:{TOOLBAR}px;--ui-bottom:40px;--ui-sidebar:280px;--ui-popover:360px;--ui-motion:150ms;--space-1:4px;--space-2:8px;--space-3:12px;--space-4:16px;--space-6:24px;--space-8:32px;--space-12:48px;--ui-font:-apple-system,BlinkMacSystemFont,'SF Pro Text','PingFang SC',sans-serif;}}"
    )
}
