//! Shared design tokens for GPUI and the embedded WebView.
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants};
use gpui_kit::*;
use std::borrow::Cow;

// IconName includes the full catalog, while Assets embeds only the toolkit defaults.
// Explicitly include our extra icons without shipping the entire Lucide catalog.
gpui_kit::assets::icon_assets!(ReaderIcons, [ListTree, NotebookPen, Type, Clock, X]);

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(icon) = ReaderIcons.load(path)? {
            return Ok(Some(icon));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ReaderIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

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
pub const READING_TOOLBAR: f32 = 32.;
pub const STATUS_BAR: f32 = 18.;
pub const RADIUS: f32 = 8.;

// Standard macOS window buttons are 14 logical pixels tall. Their inset must
// place their centers on the same axis as our 50px toolbar controls.
pub fn reader_titlebar(title: SharedString) -> TitlebarOptions {
    TitlebarOptions {
        title: Some(title),
        appears_transparent: true,
        traffic_light_position: Some(point(px(12.), px((TOOLBAR - 14.) / 2.))),
    }
}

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
    theme.colors.primary = rgb(ACTION).into();
    theme.colors.primary_foreground = rgb(BACKGROUND).into();
    theme.colors.primary_hover = rgb(TEXT).into();
    theme.colors.primary_active = rgb(TEXT).into();
    theme.colors.button_primary = rgb(ACTION).into();
    theme.colors.button_primary_foreground = rgb(BACKGROUND).into();
    theme.colors.button_primary_hover = rgb(TEXT).into();
    theme.colors.button_primary_active = rgb(TEXT).into();
    theme.tokens.button_primary = Hsla::from(rgb(ACTION)).into();
    theme.tokens.button_primary_hover = Hsla::from(rgb(TEXT)).into();
    theme.tokens.button_primary_active = Hsla::from(rgb(TEXT)).into();
    Theme::sync_base(cx);
}

pub fn button(id: impl Into<ElementId>, label: &str, _cx: &App) -> Button {
    Button::new(id)
        .label(label.to_owned())
        .h(px(CONTROL))
        .rounded(px(RADIUS))
        .primary()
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

/// Lay out a single line against its final pixel bounds, rather than an
/// unconstrained intrinsic width supplied by a nested flex/block measurement.
/// The surrounding div keeps the full text for its tooltip and interaction.
pub fn ellipsis_text(text: impl Into<SharedString>) -> impl IntoElement {
    let text = text.into();
    // Metadata occasionally contains newlines; this is always a single UI row.
    let text: SharedString = text.replace(['\n', '\r'], " ").into();
    canvas(
        move |bounds, window, _cx| {
            let style = window.text_style();
            let font_size = style.font_size.to_pixels(window.rem_size());
            let runs = [style.to_run(text.len())];
            let full_line = window
                .text_system()
                .shape_line(text.clone(), font_size, &runs, None);
            if full_line.width <= bounds.size.width {
                return full_line;
            }
            let ellipsis: SharedString = "…".into();
            let mut run = style.to_run(ellipsis.len());
            let suffix = window
                .text_system()
                .shape_line(ellipsis, font_size, &[run.clone()], None);
            if suffix.width > bounds.size.width {
                return window
                    .text_system()
                    .shape_line("".into(), font_size, &[], None);
            }
            // Use the shaped glyph positions, including fallback fonts. The
            // toolkit's per-character estimate can undercount Chinese widths.
            let mut end = full_line
                .index_for_x(bounds.size.width - suffix.width)
                .unwrap_or(0);
            loop {
                let shortened: SharedString = format!("{}…", &text[..end]).into();
                run.len = shortened.len();
                let line =
                    window
                        .text_system()
                        .shape_line(shortened, font_size, &[run.clone()], None);
                if line.width <= bounds.size.width || end == 0 {
                    return line;
                }
                // Appending the suffix can affect shaping at the join. Retreat
                // by a complete glyph cluster until the entire line fits.
                end = full_line
                    .runs
                    .iter()
                    .flat_map(|run| &run.glyphs)
                    .map(|glyph| glyph.index)
                    .filter(|index| *index < end)
                    .max()
                    .unwrap_or(0);
            }
        },
        |bounds, line, window, cx| {
            if let Err(error) = line.paint(
                bounds.origin,
                bounds.size.height,
                TextAlign::Left,
                None,
                window,
                cx,
            ) {
                eprintln!("绘制单行文本失败：{error}");
            }
        },
    )
    .size_full()
}

pub fn css_tokens() -> String {
    format!(
        ":root{{--ui-bg:#{BACKGROUND:06x};--ui-secondary:#{SECONDARY:06x};--ui-hover:#{HOVER:06x};--ui-selected:#{SELECTED:06x};--ui-border:#{BORDER:06x};--ui-text:#{TEXT:06x};--ui-muted:#{MUTED:06x};--ui-faint:#{FAINT:06x};--ui-action:#{ACTION:06x};--ui-on-action:#{BACKGROUND:06x};--ui-reader-ink:#{ACTION:06x};--ui-title:{TITLE}px;--ui-section:15px;--ui-body:{BODY}px;--ui-small:{SMALL}px;--ui-icon:18px;--ui-control:{CONTROL}px;--ui-radius:{RADIUS}px;--ui-radius-sm:6px;--ui-radius-popover:12px;--ui-toolbar:{TOOLBAR}px;--ui-bottom:{READING_TOOLBAR}px;--ui-status:{STATUS_BAR}px;--ui-sidebar:280px;--ui-popover:360px;--ui-motion:150ms;--space-1:4px;--space-2:8px;--space-3:12px;--space-4:16px;--space-6:24px;--space-8:32px;--space-12:48px;--ui-font:-apple-system,BlinkMacSystemFont,'SF Pro Text','PingFang SC',sans-serif;}}"
    )
}

#[cfg(test)]
mod tests {
    use super::AppAssets;
    use gpui_kit::AssetSource;
    use gpui_kit::assets::IconName;

    #[test]
    fn every_native_ui_icon_is_embedded_and_valid_svg() {
        // Read the actual call sites so adding an unregistered icon fails this test.
        for source in [
            include_str!("history_view.rs"),
            include_str!("reader_window.rs"),
        ] {
            for usage in source.split("IconName::").skip(1) {
                let name: String = usage
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric())
                    .collect();
                let icon = IconName::ALL
                    .iter()
                    .find(|icon| format!("{icon:?}") == name)
                    .unwrap_or_else(|| panic!("Unknown icon: {name}"));
                let path = icon.path();
                let bytes = AppAssets
                    .load(&path)
                    .unwrap_or_else(|error| panic!("Missing icon {name}: {error}"))
                    .unwrap_or_else(|| panic!("Icon {name} is not embedded"));
                let svg = std::str::from_utf8(&bytes).unwrap();
                assert_eq!(
                    roxmltree::Document::parse(svg)
                        .unwrap()
                        .root_element()
                        .tag_name()
                        .name(),
                    "svg",
                    "{name}"
                );
            }
        }
    }
}
