use crate::ui;
use crate::{
    AppState, NextPage, PrevPage, ToggleAppearance, ToggleFullscreen, ToggleNotes, ToggleToc,
    book::decode_base64,
    open_book_paths, open_or_focus_history_window, prompt_open_books,
    server::ReaderServer,
    settings::{ReadingPreferences, theme_bg},
    store::Store,
    thumbnail, update_history_metadata, update_history_progress,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use gpui_webview::WebView;
use serde_json::Value;
use std::{
    cell::RefCell,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const MAX_IPC_BODY_BYTES: usize = 8 * 1024 * 1024 + 4096;
const MAX_NON_METADATA_IPC_BYTES: usize = 64 * 1024;
const IPC_RATE_WINDOW: Duration = Duration::from_secs(1);
const IPC_MAX_PER_WINDOW: u32 = 120;

fn is_trusted_ipc_source(request_uri: &str, expected_url: &str) -> bool {
    let clean = request_uri
        .split('#')
        .next()
        .unwrap_or(request_uri)
        .split('?')
        .next()
        .unwrap_or(request_uri);
    clean == expected_url || clean.trim_end_matches('/') == expected_url.trim_end_matches('/')
}

struct IpcRateLimiter {
    window_start: Instant,
    count: u32,
}

impl IpcRateLimiter {
    fn new() -> Self {
        Self {
            window_start: Instant::now(),
            count: 0,
        }
    }

    fn allow(&mut self, now: Instant) -> bool {
        if now.saturating_duration_since(self.window_start) >= IPC_RATE_WINDOW {
            self.window_start = now;
            self.count = 0;
        }
        if self.count >= IPC_MAX_PER_WINDOW {
            return false;
        }
        self.count += 1;
        true
    }
}

fn is_valid_highlight_color(color: &str) -> bool {
    matches!(
        color,
        "#FFE066" | "#86EFAC" | "#93C5FD" | "#F9A8D4" | "#FCA5A5"
    )
}

pub struct ReaderWindow {
    webview: Entity<WebView>,
    focus_handle: FocusHandle,
    theme: String,
    book_id: i64,
    book_title: String,
    chrome_visible: bool,
    _server: ReaderServer,
}

impl ReaderWindow {
    pub fn new(
        window: &mut Window,
        cx: &mut App,
        server: ReaderServer,
        store: Rc<Store>,
        book_id: i64,
        initial_theme: String,
        log_ipc: bool,
    ) -> Entity<Self> {
        let url = server.url.clone();
        let origin = server.origin.clone();
        let ipc_store = store.clone();
        let async_app = cx.to_async();
        let bg_executor = cx.background_executor().clone();
        let window_handle = window.window_handle();
        let focus_handle = cx.focus_handle();
        let book_title = store
            .get_entry(book_id)
            .ok()
            .flatten()
            .map(|entry| entry.title)
            .unwrap_or_else(|| "阅读默认设置".into());
        window.focus(&focus_handle, cx);
        cx.new(|cx| {
            let weak_self: WeakEntity<Self> = cx.entity().downgrade();
            let webview = cx.new(|cx| {
                let allowed_url = url.clone();
                let expected_ipc_url = url.clone();
                let allowed_blob_url = format!("blob:{origin}");
                let rate_limiter = RefCell::new(IpcRateLimiter::new());
                let cover_sync_started = AtomicBool::new(false);
                let builder = wry::WebViewBuilder::new()
                    .with_initialization_script("window.versoNativeToolbar = true;")
                    .with_url(&url)
                    .with_navigation_handler(move |next| {
                        next.starts_with(&allowed_url)
                            || next.starts_with(&allowed_blob_url)
                            || next == "about:blank"
                    })
                    .with_ipc_handler(move |request| {
                        let source_uri = request.uri().to_string();
                        if !is_trusted_ipc_source(&source_uri, &expected_ipc_url) {
                            return;
                        }
                        if !rate_limiter.borrow_mut().allow(Instant::now()) {
                            return;
                        }
                        let body = request.body();
                        if body.len() > MAX_IPC_BODY_BYTES {
                            return;
                        }
                        if log_ipc {
                            if body.len() <= 2048 {
                                eprintln!("[foliate-js] {body}");
                            } else {
                                eprintln!("[foliate-js] ({} bytes)", body.len());
                            }
                        }
                        let Ok(message) = serde_json::from_str::<Value>(body) else {
                            return;
                        };
                        if message.get("managed").and_then(Value::as_bool) != Some(true) {
                            return;
                        }
                        let kind = message.get("kind").and_then(Value::as_str);
                        if kind != Some("metadata") && body.len() > MAX_NON_METADATA_IPC_BYTES {
                            return;
                        }
                        let cfi = message
                            .get("cfi")
                            .and_then(Value::as_str)
                            .filter(|cfi| cfi.starts_with("epubcfi(") && cfi.len() < 4096);
                        let mut should_refresh_history = false;
                        let mut progress_update: Option<(f64, Option<String>)> = None;
                        let result = match kind {
                            Some("ui-state") => {
                                let visible = message
                                    .get("visible")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(true);
                                let title = message
                                    .get("title")
                                    .and_then(Value::as_str)
                                    .filter(|title| title.len() < 4096)
                                    .map(str::to_owned);
                                let weak = weak_self.clone();
                                let app = async_app.clone();
                                app.spawn(async move |cx| {
                                    cx.update(|cx| {
                                        if let Some(view) = weak.upgrade() {
                                            view.update(cx, |this, cx| {
                                                this.chrome_visible = visible;
                                                if let Some(title) = title {
                                                    this.book_title = title;
                                                }
                                                cx.notify();
                                            });
                                        }
                                    });
                                })
                                .detach();
                                return;
                            }
                            Some("open-file") => {
                                let app = async_app.clone();
                                app.spawn(async move |cx| {
                                    cx.update(prompt_open_books);
                                })
                                .detach();
                                return;
                            }
                            Some("show-history") => {
                                let app = async_app.clone();
                                app.spawn(async move |cx| {
                                    cx.update(open_or_focus_history_window);
                                })
                                .detach();
                                return;
                            }
                            Some("show-preferences") => {
                                let app = async_app.clone();
                                app.spawn(async move |cx| {
                                    cx.update(crate::open_preferences);
                                })
                                .detach();
                                return;
                            }
                            Some("self-test-complete") => {
                                let app = async_app.clone();
                                app.spawn(async move |cx| {
                                    cx.update(|cx| {
                                        let state = cx.global_mut::<AppState>();
                                        let completed = state.pending_self_tests.remove(&book_id);
                                        if completed
                                            && state.self_test_mode
                                            && state.pending_self_tests.is_empty()
                                            && state.opening_paths.is_empty()
                                        {
                                            crate::open_preferences(cx);
                                        }
                                    });
                                })
                                .detach();
                                return;
                            }
                            Some("window-double-click") => {
                                let app = async_app.clone();
                                app.spawn(async move |cx| {
                                    cx.update(|cx| {
                                        let _ = window_handle.update(cx, |_, window, _| {
                                            window.titlebar_double_click()
                                        });
                                    });
                                })
                                .detach();
                                return;
                            }
                            Some("settings") => {
                                let Some(patch) = message.get("patch") else {
                                    return;
                                };
                                let result = ReadingPreferences::save_patch(
                                    &ipc_store,
                                    if book_id == 0 { None } else { Some(book_id) },
                                    patch,
                                );
                                let app = async_app.clone();
                                let error = result.as_ref().err().map(ToString::to_string);
                                let weak = weak_self.clone();
                                app.spawn(async move |cx| {
                                    cx.update(|cx| {
                                        crate::refresh_reading_preferences(cx);
                                        if let Some(error) = error
                                            && let Some(entity) = weak.upgrade()
                                        {
                                            entity.update(cx, |this, cx| {
                                                let script = format!(
                                                    "window.readingSettingsError?.({})",
                                                    serde_json::json!(error)
                                                );
                                                this.webview.update(cx, |view, _| {
                                                    let _ = view.raw().evaluate_script(&script);
                                                });
                                            });
                                        }
                                    });
                                })
                                .detach();
                                result
                            }
                            Some("theme") => {
                                let Some(theme) = message.get("theme") else {
                                    return;
                                };
                                let result = ReadingPreferences::save_patch(
                                    &ipc_store,
                                    None,
                                    &serde_json::json!({"theme":theme}),
                                );
                                let app = async_app.clone();
                                app.spawn(async move |cx| {
                                    cx.update(crate::refresh_reading_preferences);
                                })
                                .detach();
                                result
                            }
                            Some("preferences-ready") => {
                                let app = async_app.clone();
                                let weak = weak_self.clone();
                                app.spawn(async move |cx| {
                                    cx.update(|cx| {
                                        if let Some(entity) = weak.upgrade() {
                                            entity.update(cx, |this, cx| {
                                                this.refresh_preferences(cx)
                                            });
                                        }
                                    });
                                })
                                .detach();
                                return;
                            }
                            Some("relocate") => {
                                let fraction = message
                                    .get("fraction")
                                    .and_then(Value::as_f64)
                                    .filter(|fraction| {
                                        fraction.is_finite() && (0.0..=1.0).contains(fraction)
                                    });
                                let chapter = message
                                    .get("chapter")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .filter(|text| !text.is_empty() && text.len() < 512);
                                match (cfi, fraction) {
                                    (Some(cfi), Some(fraction)) => {
                                        progress_update =
                                            Some((fraction, chapter.map(str::to_owned)));
                                        ipc_store.save_progress(book_id, cfi, fraction, chapter)
                                    }
                                    _ => return,
                                }
                            }
                            Some("highlight") => {
                                let text = message
                                    .get("text")
                                    .and_then(Value::as_str)
                                    .filter(|text| !text.is_empty() && text.len() < 16384);
                                let color = message
                                    .get("color")
                                    .and_then(Value::as_str)
                                    .filter(|color| is_valid_highlight_color(color));
                                match (cfi, text, color) {
                                    (Some(cfi), Some(text), Some(color)) => ipc_store
                                        .add_annotation(book_id, cfi, color, text)
                                        .map(|_| ()),
                                    _ => return,
                                }
                            }
                            Some("annotation-color") => {
                                let color = message
                                    .get("color")
                                    .and_then(Value::as_str)
                                    .filter(|color| is_valid_highlight_color(color));
                                match (cfi, color) {
                                    (Some(cfi), Some(color)) => {
                                        ipc_store.recolor_annotation(book_id, cfi, color)
                                    }
                                    _ => return,
                                }
                            }
                            Some("annotation-delete") => match cfi {
                                Some(cfi) => ipc_store.delete_annotation(book_id, cfi),
                                None => return,
                            },
                            Some("metadata") => {
                                let title = message
                                    .get("title")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .filter(|text| !text.is_empty() && text.len() < 512)
                                    .map(str::to_owned);
                                let author = message
                                    .get("author")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .filter(|text| !text.is_empty() && text.len() < 512)
                                    .map(str::to_owned);
                                let cover_b64 = message
                                    .get("coverBase64")
                                    .and_then(Value::as_str)
                                    .filter(|raw| !raw.is_empty() && raw.len() < 8 * 1024 * 1024)
                                    .map(str::to_owned);
                                if let Some(raw_b64) = cover_b64 {
                                    if cover_sync_started.swap(true, Ordering::Relaxed) {
                                        return;
                                    }
                                    let app = async_app.clone();
                                    let bg = bg_executor.clone();
                                    app.spawn(async move |cx| {
                                        let cover = bg
                                            .spawn(async move {
                                                let decoded = decode_base64(&raw_b64)?;
                                                Some(
                                                    thumbnail::downscale_cover(
                                                        &decoded,
                                                        thumbnail::COVER_MAX_PX,
                                                    )
                                                    .unwrap_or(decoded),
                                                )
                                            })
                                            .await;
                                        cx.update(|cx| {
                                            let store = cx.global::<AppState>().store.clone();
                                            match store.update_metadata_prepared(
                                                book_id,
                                                title.as_deref(),
                                                author.as_deref(),
                                                cover.as_deref(),
                                            ) {
                                                Ok(true) => {
                                                    if let Ok(Some(updated)) =
                                                        store.get_entry(book_id)
                                                    {
                                                        update_history_metadata(updated, cx);
                                                    }
                                                }
                                                Ok(false) => {}
                                                Err(error) => {
                                                    eprintln!("保存阅读数据失败：{error}")
                                                }
                                            }
                                        });
                                    })
                                    .detach();
                                    return;
                                }
                                match ipc_store.update_metadata_prepared(
                                    book_id,
                                    title.as_deref(),
                                    author.as_deref(),
                                    None,
                                ) {
                                    Ok(changed) => {
                                        should_refresh_history = changed;
                                        Ok(())
                                    }
                                    Err(error) => Err(error),
                                }
                            }
                            _ => return,
                        };
                        if let Err(error) = result {
                            eprintln!("保存阅读数据失败：{error}");
                        } else if should_refresh_history {
                            let app = async_app.clone();
                            app.spawn(async move |cx| {
                                cx.update(|cx| {
                                    let store = cx.global::<AppState>().store.clone();
                                    if let Ok(Some(updated)) = store.get_entry(book_id) {
                                        update_history_metadata(updated, cx);
                                    }
                                });
                            })
                            .detach();
                        } else if let Some((fraction, chapter)) = progress_update {
                            let app = async_app.clone();
                            app.spawn(async move |cx| {
                                cx.update(|cx| {
                                    update_history_progress(book_id, fraction, chapter, cx);
                                });
                            })
                            .detach();
                        }
                    });
                WebView::build(builder, window, cx).expect("无法创建 macOS WebView")
            });
            Self {
                webview,
                focus_handle,
                theme: initial_theme,
                book_id,
                book_title,
                chrome_visible: false,
                _server: server,
            }
        })
    }

    pub fn refresh_preferences(&mut self, cx: &mut Context<Self>) {
        let store = cx.global::<AppState>().store.clone();
        if let Ok(snapshot) = ReadingPreferences::snapshot(&store, self.book_id) {
            self.theme = snapshot["effective"]["theme"]
                .as_str()
                .unwrap_or("light")
                .to_owned();
            let script = format!("window.receiveReadingPreferences?.({snapshot})");
            self.webview.update(cx, |view, _| {
                let _ = view.raw().evaluate_script(&script);
            });
            cx.notify();
        }
    }

    fn send(&self, command: &str, cx: &mut Context<Self>) {
        let script = format!("window.readerFromRust?.('{command}')");
        self.webview.update(cx, |view, _| {
            if let Err(error) = view.raw().evaluate_script(&script) {
                eprintln!("发送命令失败：{error}");
            }
        });
    }
}

impl Render for ReaderWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = rgb(theme_bg(&self.theme));
        v_flex()
            .size_full()
            .bg(bg)
            .key_context("ReaderWindow")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &PrevPage, _, cx| this.send("previous", cx)))
            .on_action(cx.listener(|this, _: &NextPage, _, cx| this.send("next", cx)))
            .on_action(cx.listener(|this, _: &ToggleToc, _, cx| this.send("toc", cx)))
            .on_action(cx.listener(|this, _: &ToggleNotes, _, cx| this.send("notes", cx)))
            .on_action(cx.listener(|this, _: &ToggleAppearance, _, cx| this.send("appearance", cx)))
            .on_action(|_: &ToggleFullscreen, window, _| window.toggle_fullscreen())
            .on_drop(|paths: &ExternalPaths, _, cx| {
                let paths = paths.paths().to_vec();
                cx.defer(move |cx| open_book_paths(paths, false, cx));
            })
            .child(
                h_flex()
                    .id("native-reading-toolbar")
                    .h(px(ui::TOOLBAR))
                    .w_full()
                    .flex_shrink_0()
                    .items_center()
                    .px(px(12.))
                    .bg(if self.chrome_visible || self.book_id == 0 {
                        rgb(ui::BACKGROUND)
                    } else {
                        bg
                    })
                    .when(self.chrome_visible || self.book_id == 0, |bar| {
                        bar.border_b_1().border_color(rgb(ui::BORDER))
                    })
                    .on_hover(cx.listener(|this, hovered, _, cx| {
                        if *hovered {
                            this.send("show-chrome", cx);
                        }
                    }))
                    .child(
                        h_flex()
                            .w(px(168.))
                            .h_full()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .w(px(if window.is_fullscreen() { 0. } else { 68. }))
                                    .h_full()
                                    .flex_shrink_0()
                                    .window_control_area(WindowControlArea::Drag),
                            )
                            .when(self.book_id > 0 && self.chrome_visible, |bar| {
                                bar.child(
                                    ui::icon_button(
                                        "history",
                                        IconName::ArrowLeft,
                                        "返回最近阅读（⇧⌘O）",
                                        cx,
                                    )
                                    .on_click(|_, _, cx| cx.defer(open_or_focus_history_window)),
                                )
                                .child(
                                    ui::icon_button("toc", IconName::ListTree, "目录（⇧⌘T）", cx)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.send("toc", cx)),
                                        ),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("reader-window-title")
                            .w_0()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .window_control_area(WindowControlArea::Drag)
                            .on_mouse_down(MouseButton::Left, |event, window, _| {
                                if event.click_count == 2 {
                                    window.titlebar_double_click();
                                } else {
                                    window.start_window_move();
                                }
                            })
                            .when(self.chrome_visible || self.book_id == 0, |view| {
                                let title = self.book_title.clone();
                                view.child(
                                    div()
                                        .id("native-book-title")
                                        .w_full()
                                        .min_w_0()
                                        .truncate()
                                        .text_center()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(ui::TEXT))
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(title.clone()).build(window, cx)
                                        })
                                        .child(self.book_title.clone()),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .w(px(168.))
                            .h_full()
                            .flex_shrink_0()
                            .items_center()
                            .justify_end()
                            .when(self.book_id > 0 && self.chrome_visible, |bar| {
                                bar.child(
                                    ui::icon_button(
                                        "open-book",
                                        IconName::FolderOpen,
                                        "打开电子书（⌘O）",
                                        cx,
                                    )
                                    .on_click(|_, _, cx| prompt_open_books(cx)),
                                )
                                .child(
                                    ui::icon_button(
                                        "notes",
                                        IconName::NotebookPen,
                                        "高亮与笔记（⇧⌘N）",
                                        cx,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| this.send("notes", cx))),
                                )
                                .child(
                                    ui::icon_button(
                                        "appearance",
                                        IconName::Type,
                                        "阅读外观（⇧⌘A）",
                                        cx,
                                    )
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.send("appearance", cx)),
                                    ),
                                )
                                .child(
                                    ui::icon_button(
                                        "immersive",
                                        IconName::Minimize2,
                                        "沉浸阅读（Esc）",
                                        cx,
                                    )
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.send("hide-chrome", cx)),
                                    ),
                                )
                            }),
                    ),
            )
            .child(div().flex_1().w_full().child(self.webview.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::{IPC_MAX_PER_WINDOW, IPC_RATE_WINDOW, IpcRateLimiter, is_trusted_ipc_source};
    use std::time::Instant;

    #[test]
    fn validates_ipc_source_uri_strictly() {
        let expected = "http://127.0.0.1:45678/w/abcdef0123456789/";
        assert!(is_trusted_ipc_source(expected, expected));
        assert!(is_trusted_ipc_source(
            "http://127.0.0.1:45678/w/abcdef0123456789/#sec1",
            expected
        ));
        assert!(!is_trusted_ipc_source(
            "blob:http://127.0.0.1:45678/11111111-2222-3333-4444-555555555555",
            expected
        ));
        assert!(!is_trusted_ipc_source(
            "http://127.0.0.1:45678/w/other_token/",
            expected
        ));
        assert!(!is_trusted_ipc_source(
            "https://attacker.example/",
            expected
        ));
        assert!(!is_trusted_ipc_source("about:blank", expected));
    }

    #[test]
    fn rate_limits_ipc_bursts_and_resets_after_window() {
        let mut limiter = IpcRateLimiter::new();
        let t0 = Instant::now();
        limiter.window_start = t0;
        for _ in 0..IPC_MAX_PER_WINDOW {
            assert!(limiter.allow(t0));
        }
        assert!(!limiter.allow(t0));
        assert!(limiter.allow(t0 + IPC_RATE_WINDOW));
    }
}
