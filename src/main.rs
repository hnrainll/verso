mod book;
mod epub;
mod history_view;
mod reader_window;
mod server;
mod settings;
mod store;
mod thumbnail;
mod ui;

use anyhow::Context as _;
use book::{BookFormat, is_supported_book_path, parse_book_file};
use gpui_kit::*;
use history_view::HistoryView;
use percent_encoding::percent_decode_str;
use reader_window::ReaderWindow;
use serde_json::{Value, json};
use server::start_server;
use settings::ReadingPreferences;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    env,
    path::{Path, PathBuf},
    rc::Rc,
};
use store::{HistoryEntry, Store, hash_file, normalize_path};

actions!(
    verso,
    [
        OpenFile,
        ShowHistory,
        CloseWindow,
        QuitApp,
        PrevPage,
        NextPage,
        ToggleToc,
        ToggleNotes,
        ToggleAppearance,
        ToggleFullscreen,
        ShowPreferences,
    ]
);

struct OpenBookRegistry<H: Copy + Eq> {
    by_id: HashMap<i64, (PathBuf, H)>,
}

impl<H: Copy + Eq> OpenBookRegistry<H> {
    fn new() -> Self {
        Self {
            by_id: HashMap::new(),
        }
    }

    fn insert(&mut self, book_id: i64, canonical_path: PathBuf, handle: H) {
        self.by_id.insert(book_id, (canonical_path, handle));
    }

    fn remove(&mut self, book_id: i64) {
        self.by_id.remove(&book_id);
    }

    fn get_live_by_id(&mut self, book_id: i64, is_live: impl Fn(H) -> bool) -> Option<H> {
        let &(_, handle) = self.by_id.get(&book_id)?;
        if is_live(handle) {
            Some(handle)
        } else {
            self.by_id.remove(&book_id);
            None
        }
    }

    fn get_live_by_path(
        &mut self,
        canonical_path: &Path,
        is_live: impl Fn(H) -> bool,
    ) -> Option<(i64, H)> {
        self.by_id.retain(|_, (_, handle)| is_live(*handle));
        self.by_id
            .iter()
            .find(|(_, (path, _))| path == canonical_path)
            .map(|(&id, (_, handle))| (id, *handle))
    }
}

struct AppState {
    store: Rc<Store>,
    history_window: Option<(AnyWindowHandle, WeakEntity<HistoryView>)>,
    open_books: OpenBookRegistry<AnyWindowHandle>,
    opening_paths: HashSet<PathBuf>,
    last_error: Option<String>,
    preferences_window: Option<AnyWindowHandle>,
    reader_views: Vec<WeakEntity<ReaderWindow>>,
    self_test_mode: bool,
    pending_self_tests: HashSet<i64>,
}

impl Global for AppState {}

fn refresh_reading_preferences(cx: &mut App) {
    let views = cx.global::<AppState>().reader_views.clone();
    for weak in views {
        if let Some(view) = weak.upgrade() {
            view.update(cx, |view, cx| view.refresh_preferences(cx));
        }
    }
    cx.global_mut::<AppState>()
        .reader_views
        .retain(|weak| weak.upgrade().is_some());
}

fn open_preferences(cx: &mut App) {
    if let Some(handle) = cx.global::<AppState>().preferences_window {
        if cx.windows().contains(&handle)
            && handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }
    }
    let store = cx.global::<AppState>().store.clone();
    let defaults = ReadingPreferences::defaults(&store);
    let theme = defaults["theme"].as_str().unwrap_or("light").to_owned();
    let self_test = cx.global::<AppState>().self_test_mode;
    let session = json!({"preferences":true,"selfTest":self_test,"preferencesState":{"defaults":defaults,"overrides":{},"effective":defaults},"fontFamilies":settings::installed_font_families()});
    let server = start_server(
        PathBuf::new(),
        "application/octet-stream",
        session.to_string(),
    );
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(size(px(620.), px(780.)), cx)),
        titlebar: Some(TitlebarOptions {
            title: Some("阅读默认设置".into()),
            appears_transparent: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    match gpui_kit::open_window(options, cx, move |window, cx| {
        ReaderWindow::new(window, cx, server, store, 0, theme, self_test)
    }) {
        Ok((handle, view)) => {
            let state = cx.global_mut::<AppState>();
            state.preferences_window = Some(handle);
            state.reader_views.push(view.downgrade());
        }
        Err(error) => eprintln!("无法打开阅读默认设置：{error}"),
    }
}

fn file_url_to_path(raw: &str) -> Option<PathBuf> {
    let path = if let Some(rest) = raw.strip_prefix("file://") {
        let without_host = rest.strip_prefix("localhost").unwrap_or(rest);
        let decoded = percent_decode_str(without_host).decode_utf8_lossy();
        PathBuf::from(decoded.into_owned())
    } else {
        PathBuf::from(raw)
    };
    is_supported_book_path(&path).then_some(path)
}

fn upsert_history_entry(entry: HistoryEntry, force_probe: bool, cx: &mut App) {
    let target = cx
        .global::<AppState>()
        .history_window
        .as_ref()
        .and_then(|(_, weak)| weak.upgrade());
    if let Some(view) = target {
        view.update(cx, |history, cx| {
            history.upsert_entry(entry, force_probe, cx)
        });
    }
}

fn update_history_metadata(entry: HistoryEntry, cx: &mut App) {
    let target = cx
        .global::<AppState>()
        .history_window
        .as_ref()
        .and_then(|(_, weak)| weak.upgrade());
    if let Some(view) = target {
        view.update(cx, |history, cx| history.update_metadata(entry, cx));
    }
}

fn update_history_progress(
    book_id: i64,
    fraction: f64,
    chapter_title: Option<String>,
    cx: &mut App,
) {
    let target = cx
        .global::<AppState>()
        .history_window
        .as_ref()
        .and_then(|(_, weak)| weak.upgrade());
    if let Some(view) = target {
        view.update(cx, |history, cx| {
            history.update_progress(book_id, fraction, chapter_title, cx)
        });
    }
}

fn activate_open_book_by_id(book_id: i64, cx: &mut App) -> bool {
    let windows = cx.windows();
    let handle = cx
        .global_mut::<AppState>()
        .open_books
        .get_live_by_id(book_id, |h| windows.contains(&h));
    if let Some(handle) = handle {
        if handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            return true;
        }
        cx.global_mut::<AppState>().open_books.remove(book_id);
    }
    false
}

fn activate_open_book_by_path(path: &Path, cx: &mut App) -> bool {
    let canonical = normalize_path(path);
    let windows = cx.windows();
    let matched = cx
        .global_mut::<AppState>()
        .open_books
        .get_live_by_path(&canonical, |h| windows.contains(&h));
    if let Some((book_id, handle)) = matched {
        if handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            return true;
        }
        cx.global_mut::<AppState>().open_books.remove(book_id);
    }
    false
}

fn open_or_focus_history_window(cx: &mut App) {
    if let Some((handle, weak)) = cx.global::<AppState>().history_window.clone() {
        let focused = cx.windows().contains(&handle)
            && handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok();
        if focused {
            if let Some(view) = weak.upgrade() {
                view.update(cx, |history, cx| history.reload(false, cx));
            }
            return;
        }
        cx.global_mut::<AppState>().history_window = None;
    }

    let store = cx.global::<AppState>().store.clone();
    let error = cx.global_mut::<AppState>().last_error.take();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(size(px(900.), px(680.)), cx)),
        titlebar: Some(TitlebarOptions {
            title: Some("Verso".into()),
            appears_transparent: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    match gpui_kit::open_window(options, cx, move |window, cx| {
        let view = HistoryView::new(store, error, cx);
        window.focus(&view.focus_handle(cx), cx);
        view
    }) {
        Ok((handle, entity)) => {
            cx.global_mut::<AppState>().history_window = Some((handle, entity.downgrade()));
        }
        Err(error) => eprintln!("无法打开最近阅读窗口：{error}"),
    }
}

fn open_reader_for_entry(entry: HistoryEntry, self_test: bool, cx: &mut App) -> anyhow::Result<()> {
    if !self_test && activate_open_book_by_id(entry.id, cx) {
        return Ok(());
    }

    let store = cx.global::<AppState>().store.clone();
    let annotations: Vec<Value> = store
        .annotations(entry.id)
        .context("无法读取高亮")?
        .into_iter()
        .map(|annotation| {
            json!({
                "id": annotation.id,
                "cfi": annotation.cfi,
                "color": annotation.color,
                "type": annotation.kind,
                "text": annotation.text,
            })
        })
        .collect();
    let location = match entry.cfi.as_deref() {
        Some(cfi) if cfi.starts_with("epubcfi(") => Some(json!(cfi)),
        _ if entry.fraction.is_finite() && entry.fraction > 0.0 && entry.fraction <= 1.0 => {
            Some(json!({ "fraction": entry.fraction }))
        }
        _ => None,
    };
    let preferences = ReadingPreferences::snapshot(&store, entry.id)?;
    let initial_theme = preferences["effective"]["theme"]
        .as_str()
        .unwrap_or("light")
        .to_owned();
    let format = BookFormat::from_path(&entry.file_path).unwrap_or(BookFormat::Epub);
    let file_name = entry
        .file_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("book.epub");
    let has_cover = entry.cover_path.as_ref().is_some_and(|p| p.exists());
    let session = json!({
        "title": entry.title,
        "author": entry.author,
        "fileName": file_name,
        "mimeType": format.mime_type(),
        "hasCover": has_cover,
        "selfTest": self_test,
        "location": location,
        "annotations": annotations,
        "preferencesState": preferences,
        "fontFamilies": settings::installed_font_families(),
    })
    .to_string();
    let server = start_server(entry.file_path.clone(), format.mime_type(), session);
    let title = entry.title.clone();
    let book_id = entry.id;
    let window_bounds = if self_test {
        WindowBounds::centered(size(px(1140.), px(780.)), cx)
    } else if let Some(display) = cx.primary_display() {
        WindowBounds::Windowed(display.visible_bounds())
    } else {
        WindowBounds::centered(size(px(1140.), px(780.)), cx)
    };
    let options = WindowOptions {
        window_bounds: Some(window_bounds),
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    let log_ipc = cfg!(debug_assertions) || self_test;
    let canonical_path = normalize_path(&entry.file_path);
    let (handle, view) = gpui_kit::open_window(options, cx, move |window, cx| {
        ReaderWindow::new(window, cx, server, store, book_id, initial_theme, log_ipc)
    })?;
    cx.global_mut::<AppState>()
        .reader_views
        .push(view.downgrade());
    if self_test {
        cx.global_mut::<AppState>()
            .pending_self_tests
            .insert(book_id);
    }
    cx.global_mut::<AppState>()
        .open_books
        .insert(book_id, canonical_path, handle);
    cx.defer(move |cx| upsert_history_entry(entry, false, cx));
    Ok(())
}

fn show_book_errors(errors: Vec<String>, cx: &mut App) {
    if errors.is_empty() {
        return;
    }
    let message = errors.join("\n");
    cx.defer(move |cx| {
        if let Some(view) = cx
            .global::<AppState>()
            .history_window
            .as_ref()
            .and_then(|(_, weak)| weak.upgrade())
        {
            view.update(cx, |history, cx| history.set_error(Some(message), cx));
        } else {
            cx.global_mut::<AppState>().last_error = Some(message);
            open_or_focus_history_window(cx);
        }
    });
}

fn open_book_paths(paths: Vec<PathBuf>, self_test: bool, cx: &mut App) {
    let mut queued = Vec::new();
    for path in paths {
        if !is_supported_book_path(&path) {
            continue;
        }
        if !self_test && activate_open_book_by_path(&path, cx) {
            continue;
        }
        let dedup_key = normalize_path(&path);
        if cx
            .global_mut::<AppState>()
            .opening_paths
            .insert(dedup_key.clone())
        {
            queued.push((path, dedup_key));
        }
    }
    if queued.is_empty() {
        return;
    }

    let bg = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        let mut errors = Vec::new();
        for (path, dedup_key) in queued {
            let task_path = path.clone();
            let prepared = bg
                .spawn(async move {
                    let file_hash = hash_file(&task_path)?;
                    let parsed = parse_book_file(&task_path)
                        .with_context(|| format!("无法解析 {}", task_path.display()))?;
                    Ok::<_, anyhow::Error>((file_hash, parsed))
                })
                .await;

            let _ = cx.update(|cx| {
                cx.global_mut::<AppState>().opening_paths.remove(&dedup_key);
                let outcome = prepared.and_then(|(file_hash, parsed)| {
                    let store = cx.global::<AppState>().store.clone();
                    let entry = store.record_open_with_hash(&path, &file_hash, &parsed)?;
                    open_reader_for_entry(entry, self_test, cx)
                });
                if let Err(error) = outcome {
                    eprintln!("打开电子书失败：{error}");
                    errors.push(error.to_string());
                }
            });
        }
        if !errors.is_empty() {
            let _ = cx.update(|cx| show_book_errors(errors, cx));
        }
    })
    .detach();
}

fn prompt_open_books(cx: &mut App) {
    let result = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: Some("打开电子书".into()),
    });
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(paths))) = result.await {
            let _ = cx.update(|cx| open_book_paths(paths, false, cx));
        }
    })
    .detach();
}

fn configure_menus(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-o", OpenFile, None),
        KeyBinding::new("cmd-shift-o", ShowHistory, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
        KeyBinding::new("cmd-q", QuitApp, None),
        KeyBinding::new("cmd-,", ShowPreferences, None),
        KeyBinding::new("left", PrevPage, Some("ReaderWindow")),
        KeyBinding::new("up", PrevPage, Some("ReaderWindow")),
        KeyBinding::new("pageup", PrevPage, Some("ReaderWindow")),
        KeyBinding::new("shift-space", PrevPage, Some("ReaderWindow")),
        KeyBinding::new("right", NextPage, Some("ReaderWindow")),
        KeyBinding::new("down", NextPage, Some("ReaderWindow")),
        KeyBinding::new("pagedown", NextPage, Some("ReaderWindow")),
        KeyBinding::new("space", NextPage, Some("ReaderWindow")),
        KeyBinding::new("cmd-shift-t", ToggleToc, Some("ReaderWindow")),
        KeyBinding::new("cmd-shift-n", ToggleNotes, Some("ReaderWindow")),
        KeyBinding::new("cmd-shift-a", ToggleAppearance, Some("ReaderWindow")),
        KeyBinding::new("ctrl-cmd-f", ToggleFullscreen, Some("ReaderWindow")),
    ]);
    cx.on_action(|_: &OpenFile, cx| prompt_open_books(cx));
    cx.on_action(|_: &ShowHistory, cx| cx.defer(open_or_focus_history_window));
    cx.on_action(|_: &ShowPreferences, cx| cx.defer(open_preferences));
    cx.on_action(|_: &CloseWindow, cx| {
        cx.defer(|cx| {
            if let Some(window) = cx.active_window() {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
        });
    });
    cx.on_action(|_: &QuitApp, cx| cx.quit());
    cx.set_menus(vec![
        Menu::new("Verso").items([
            MenuItem::action("阅读默认设置…", ShowPreferences),
            MenuItem::separator(),
            MenuItem::action("退出 Verso", QuitApp),
        ]),
        Menu::new("文件").items([
            MenuItem::action("打开电子书…", OpenFile),
            MenuItem::action("最近阅读", ShowHistory),
            MenuItem::separator(),
            MenuItem::action("关闭窗口", CloseWindow),
        ]),
        Menu::new("阅读").items([
            MenuItem::action("上一页", PrevPage),
            MenuItem::action("下一页", NextPage),
            MenuItem::separator(),
            MenuItem::action("目录", ToggleToc),
            MenuItem::action("高亮列表", ToggleNotes),
            MenuItem::action("外观与排版", ToggleAppearance),
            MenuItem::separator(),
            MenuItem::action("切换全屏", ToggleFullscreen),
        ]),
    ]);
}

fn main() {
    let mut self_test = false;
    let mut initial_paths = Vec::new();
    for arg in env::args_os().skip(1) {
        if arg == std::ffi::OsStr::new("--self-test") {
            self_test = true;
        } else {
            initial_paths.push(PathBuf::from(arg));
        }
    }

    let store = Rc::new(Store::open().expect("无法打开阅读历史数据库"));
    let pending_urls: Rc<RefCell<Vec<PathBuf>>> = Rc::new(RefCell::new(Vec::new()));
    let async_handle: Rc<RefCell<Option<AsyncApp>>> = Rc::new(RefCell::new(None));

    let app = gpui_kit::application().with_assets(gpui_kit::assets::Assets);

    let url_queue = pending_urls.clone();
    let url_app = async_handle.clone();
    app.on_open_urls(move |urls| {
        let paths: Vec<PathBuf> = urls.iter().filter_map(|u| file_url_to_path(u)).collect();
        if paths.is_empty() {
            return;
        }
        if let Some(app) = url_app.borrow().clone() {
            app.spawn(async move |cx| {
                let _ = cx.update(|cx| open_book_paths(paths, false, cx));
            })
            .detach();
        } else {
            url_queue.borrow_mut().extend(paths);
        }
    });

    app.on_reopen(|cx| {
        if cx.windows().is_empty() {
            open_or_focus_history_window(cx);
        }
    });

    app.run(move |cx| {
        gpui_kit::init(cx);
        ui::init(cx);
        cx.set_global(AppState {
            store,
            history_window: None,
            open_books: OpenBookRegistry::new(),
            opening_paths: HashSet::new(),
            last_error: None,
            preferences_window: None,
            reader_views: Vec::new(),
            self_test_mode: self_test,
            pending_self_tests: HashSet::new(),
        });
        configure_menus(cx);
        *async_handle.borrow_mut() = Some(cx.to_async());

        let mut startup_paths = initial_paths;
        startup_paths.extend(pending_urls.borrow_mut().drain(..));
        if startup_paths.is_empty() {
            open_or_focus_history_window(cx);
        } else {
            open_book_paths(startup_paths, self_test, cx);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{OpenBookRegistry, file_url_to_path};
    use std::path::{Path, PathBuf};

    #[test]
    fn decodes_macos_file_urls_for_supported_books() {
        assert_eq!(
            file_url_to_path("file:///Users/demo/Books/%E4%B8%89%E4%BD%93.epub"),
            Some(PathBuf::from("/Users/demo/Books/三体.epub"))
        );
        assert_eq!(
            file_url_to_path("file://localhost/tmp/Sample%20Book.AZW3"),
            Some(PathBuf::from("/tmp/Sample Book.AZW3"))
        );
        assert_eq!(
            file_url_to_path("file:///tmp/Kindle.mobi"),
            Some(PathBuf::from("/tmp/Kindle.mobi"))
        );
        assert_eq!(
            file_url_to_path("file:///tmp/Comic.cbz"),
            Some(PathBuf::from("/tmp/Comic.cbz"))
        );
        assert_eq!(
            file_url_to_path("file:///tmp/Novel.fb2.zip"),
            Some(PathBuf::from("/tmp/Novel.fb2.zip"))
        );
        assert_eq!(file_url_to_path("file:///tmp/notes.txt"), None);
        assert_eq!(file_url_to_path("file:///tmp/manual.pdf"), None);
    }

    #[test]
    fn open_book_registry_activates_by_id_or_path_and_prunes_closed_windows() {
        let mut reg: OpenBookRegistry<u32> = OpenBookRegistry::new();
        let path_a = PathBuf::from("/books/a.epub");
        let path_b = PathBuf::from("/books/b.epub");
        reg.insert(1, path_a.clone(), 101);
        reg.insert(2, path_b.clone(), 202);

        // Duplicate open by id and canonical path hits live windows
        let live_all = |h: u32| h == 101 || h == 202;
        assert_eq!(reg.get_live_by_id(1, live_all), Some(101));
        assert_eq!(reg.get_live_by_path(&path_a, live_all), Some((1, 101)));
        assert_eq!(reg.get_live_by_path(&path_b, live_all), Some((2, 202)));

        // Close window 101 -> stale handle pruned and allows reopening
        let only_202 = |h: u32| h == 202;
        assert_eq!(reg.get_live_by_path(&path_a, only_202), None);
        assert_eq!(reg.get_live_by_id(1, only_202), None);
        assert_eq!(reg.get_live_by_path(&path_b, only_202), Some((2, 202)));

        // Reopen book 1 at a relocated path with a new window handle
        let relocated_a = PathBuf::from("/books/moved/a.epub");
        reg.insert(1, relocated_a.clone(), 303);
        let live_new = |h: u32| h == 202 || h == 303;
        assert_eq!(
            reg.get_live_by_path(Path::new("/books/a.epub"), live_new),
            None
        );
        assert_eq!(reg.get_live_by_path(&relocated_a, live_new), Some((1, 303)));
        assert_eq!(reg.get_live_by_id(1, live_new), Some(303));
    }
}
