use crate::{
    AppState, activate_open_book_by_id,
    book::{is_supported_book_path, parse_book_file},
    open_book_paths, open_reader_for_entry, prompt_open_books,
    store::{HistoryEntry, Store, hash_file},
};
use anyhow::Context as _;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const PROBE_TTL: Duration = Duration::from_secs(30);

type ProbeKey = (PathBuf, Option<PathBuf>);

#[derive(Clone, Copy, Debug)]
struct ProbeCacheEntry {
    file_exists: bool,
    cover_exists: bool,
    probed_at: Instant,
}

struct ProbeCache {
    entries: HashMap<ProbeKey, ProbeCacheEntry>,
    invalidated_at: HashMap<ProbeKey, Instant>,
    ttl: Duration,
}

impl ProbeCache {
    fn new(ttl: Duration) -> Self {
        Self {
            entries: HashMap::new(),
            invalidated_at: HashMap::new(),
            ttl,
        }
    }

    fn get_fresh(&self, key: &ProbeKey, now: Instant) -> Option<(bool, bool)> {
        let entry = self.entries.get(key)?;
        (now.saturating_duration_since(entry.probed_at) < self.ttl)
            .then_some((entry.file_exists, entry.cover_exists))
    }

    fn get_any(&self, key: &ProbeKey) -> Option<(bool, bool)> {
        self.entries
            .get(key)
            .map(|e| (e.file_exists, e.cover_exists))
    }

    fn insert_if_newer(
        &mut self,
        key: ProbeKey,
        file_exists: bool,
        cover_exists: bool,
        probed_at: Instant,
    ) -> bool {
        if self
            .invalidated_at
            .get(&key)
            .is_some_and(|&inv| probed_at < inv)
        {
            return false;
        }
        if self
            .entries
            .get(&key)
            .is_some_and(|prev| probed_at < prev.probed_at)
        {
            return false;
        }
        self.entries.insert(
            key,
            ProbeCacheEntry {
                file_exists,
                cover_exists,
                probed_at,
            },
        );
        true
    }

    fn invalidate(&mut self, key: &ProbeKey, now: Instant) {
        self.entries.remove(key);
        self.invalidated_at.insert(key.clone(), now);
    }

    fn retain_keys(&mut self, live: &std::collections::HashSet<ProbeKey>) {
        self.entries.retain(|k, _| live.contains(k));
        self.invalidated_at.retain(|k, _| live.contains(k));
    }
}

struct ProbeOutcome {
    id: i64,
    file_path: PathBuf,
    cover_path: Option<PathBuf>,
    file_exists: bool,
    cover_exists: bool,
    probed_at: Instant,
}

fn run_probe_batch(
    targets: Vec<(i64, PathBuf, Option<PathBuf>)>,
    cancel: &AtomicBool,
    mut probe_fn: impl FnMut(&Path, Option<&Path>) -> (bool, bool),
) -> Vec<ProbeOutcome> {
    let mut results = Vec::with_capacity(targets.len());
    for (id, file_path, cover_path) in targets {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let probed_at = Instant::now();
        let (file_exists, cover_exists) = probe_fn(&file_path, cover_path.as_deref());
        results.push(ProbeOutcome {
            id,
            file_path,
            cover_path,
            file_exists,
            cover_exists,
            probed_at,
        });
    }
    results
}

fn cached_home_dir() -> Option<&'static PathBuf> {
    static HOME: OnceLock<Option<PathBuf>> = OnceLock::new();
    HOME.get_or_init(dirs::home_dir).as_ref()
}

fn display_path(path: &Path) -> String {
    if let Some(home) = cached_home_dir() {
        if let Ok(relative) = path.strip_prefix(home) {
            return format!("~/{}", relative.display());
        }
    }
    path.display().to_string()
}

fn short_time(ts: &str) -> String {
    if ts.len() >= 16 {
        ts[5..16].to_owned()
    } else {
        ts.to_owned()
    }
}

#[derive(Clone)]
struct HistoryRow {
    entry: HistoryEntry,
    file_exists: bool,
    cover_exists: bool,
    display_path: String,
    short_time: String,
}

impl HistoryRow {
    fn from_entry(entry: HistoryEntry, prev: Option<(bool, bool)>) -> Self {
        let display_path = display_path(&entry.file_path);
        let short_time = short_time(&entry.last_opened_at);
        let (file_exists, cover_exists) = prev.unwrap_or((true, entry.cover_path.is_some()));
        Self {
            entry,
            file_exists,
            cover_exists,
            display_path,
            short_time,
        }
    }
}

pub struct HistoryView {
    store: Rc<Store>,
    rows: Vec<HistoryRow>,
    scroll_handle: UniformListScrollHandle,
    probe_cache: ProbeCache,
    probe_in_flight: HashMap<ProbeKey, usize>,
    active_probes: HashMap<u64, (Arc<AtomicBool>, Vec<ProbeKey>)>,
    probe_generation: u64,
    error: Option<String>,
}

impl Drop for HistoryView {
    fn drop(&mut self) {
        for (_, (cancel, _)) in self.active_probes.drain() {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl HistoryView {
    pub fn new(store: Rc<Store>, initial_error: Option<String>, cx: &mut App) -> Entity<Self> {
        let (entries, load_error) = match store.history() {
            Ok(entries) => (entries, None),
            Err(error) => (Vec::new(), Some(format!("读取历史记录失败：{error}"))),
        };
        let rows = entries
            .into_iter()
            .map(|entry| HistoryRow::from_entry(entry, None))
            .collect();
        cx.new(|cx| {
            let mut this = Self {
                store,
                rows,
                scroll_handle: UniformListScrollHandle::new(),
                probe_cache: ProbeCache::new(PROBE_TTL),
                probe_in_flight: HashMap::new(),
                active_probes: HashMap::new(),
                probe_generation: 0,
                error: initial_error.or(load_error),
            };
            this.spawn_existence_probe(false, None, cx);
            this
        })
    }

    fn spawn_existence_probe(
        &mut self,
        force_all: bool,
        forced_key: Option<&ProbeKey>,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        if force_all {
            for (_, (cancel, _)) in &self.active_probes {
                cancel.store(true, Ordering::Relaxed);
            }
        }
        let mut targets = Vec::new();
        let mut target_keys = Vec::new();
        for row in &self.rows {
            let key = (row.entry.file_path.clone(), row.entry.cover_path.clone());
            let force_this = force_all || forced_key.is_some_and(|fk| fk == &key);
            if !force_this
                && (self.probe_cache.get_fresh(&key, now).is_some()
                    || self.probe_in_flight.contains_key(&key))
            {
                continue;
            }
            if force_this {
                self.probe_cache.invalidate(&key, now);
            }
            *self.probe_in_flight.entry(key.clone()).or_insert(0) += 1;
            target_keys.push(key);
            targets.push((
                row.entry.id,
                row.entry.file_path.clone(),
                row.entry.cover_path.clone(),
            ));
        }
        if targets.is_empty() {
            return;
        }

        self.probe_generation = self.probe_generation.wrapping_add(1);
        let generation = self.probe_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        self.active_probes
            .insert(generation, (cancel.clone(), target_keys));

        let bg = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            let results = bg
                .spawn(async move {
                    run_probe_batch(targets, &cancel, |file_path, cover_path| {
                        let file_exists = file_path.exists();
                        let cover_exists = cover_path.is_some_and(Path::exists);
                        (file_exists, cover_exists)
                    })
                })
                .await;
            let _ = cx.update(|cx| {
                if let Some(view) = view.upgrade() {
                    view.update(cx, |this, cx| {
                        if let Some((_, keys)) = this.active_probes.remove(&generation) {
                            for key in keys {
                                if let Some(count) = this.probe_in_flight.get_mut(&key) {
                                    *count = count.saturating_sub(1);
                                    if *count == 0 {
                                        this.probe_in_flight.remove(&key);
                                    }
                                }
                            }
                        }
                        let mut by_id: HashMap<i64, (PathBuf, Option<PathBuf>, bool, bool)> =
                            HashMap::with_capacity(results.len());
                        for item in results {
                            let key = (item.file_path.clone(), item.cover_path.clone());
                            if this.probe_cache.insert_if_newer(
                                key,
                                item.file_exists,
                                item.cover_exists,
                                item.probed_at,
                            ) {
                                by_id.insert(
                                    item.id,
                                    (
                                        item.file_path,
                                        item.cover_path,
                                        item.file_exists,
                                        item.cover_exists,
                                    ),
                                );
                            }
                        }
                        let mut changed = false;
                        for row in &mut this.rows {
                            if let Some((file_path, cover_path, file_exists, cover_exists)) =
                                by_id.get(&row.entry.id)
                            {
                                if &row.entry.file_path == file_path
                                    && &row.entry.cover_path == cover_path
                                    && (row.file_exists != *file_exists
                                        || row.cover_exists != *cover_exists)
                                {
                                    row.file_exists = *file_exists;
                                    row.cover_exists = *cover_exists;
                                    changed = true;
                                }
                            }
                        }
                        if changed {
                            cx.notify();
                        }
                    });
                }
            });
        })
        .detach();
    }

    pub fn reload(&mut self, force_probe: bool, cx: &mut Context<Self>) {
        let prev_status: HashMap<(i64, ProbeKey), (bool, bool)> = self
            .rows
            .iter()
            .map(|row| {
                (
                    (
                        row.entry.id,
                        (row.entry.file_path.clone(), row.entry.cover_path.clone()),
                    ),
                    (row.file_exists, row.cover_exists),
                )
            })
            .collect();
        match self.store.history() {
            Ok(entries) => {
                let mut live_keys = std::collections::HashSet::with_capacity(entries.len());
                self.rows = entries
                    .into_iter()
                    .map(|entry| {
                        let key = (entry.file_path.clone(), entry.cover_path.clone());
                        let cached = self
                            .probe_cache
                            .get_any(&key)
                            .or_else(|| prev_status.get(&(entry.id, key.clone())).copied());
                        live_keys.insert(key);
                        HistoryRow::from_entry(entry, cached)
                    })
                    .collect();
                self.probe_cache.retain_keys(&live_keys);
                self.spawn_existence_probe(force_probe, None, cx);
            }
            Err(error) => self.error = Some(format!("读取历史记录失败：{error}")),
        }
        cx.notify();
    }

    pub fn upsert_entry(&mut self, entry: HistoryEntry, force_probe: bool, cx: &mut Context<Self>) {
        if !force_probe
            && self.rows.first().is_some_and(|r| {
                r.entry.id == entry.id
                    && r.entry.file_path == entry.file_path
                    && r.entry.cover_path == entry.cover_path
                    && r.entry.title == entry.title
                    && r.entry.author == entry.author
                    && r.entry.last_opened_at == entry.last_opened_at
            })
        {
            return;
        }
        let now = Instant::now();
        let key = (entry.file_path.clone(), entry.cover_path.clone());
        if force_probe {
            self.probe_cache.invalidate(&key, now);
        }
        let prev = self.rows.iter().position(|r| r.entry.id == entry.id).map(|idx| {
            let old = self.rows.remove(idx);
            let old_key = (old.entry.file_path, old.entry.cover_path);
            if old_key != key {
                self.probe_cache.invalidate(&old_key, now);
                None
            } else {
                Some((old.file_exists, old.cover_exists))
            }
        });
        let cached = if force_probe {
            None
        } else {
            self.probe_cache
                .get_any(&key)
                .or_else(|| prev.flatten())
        };
        self.rows.insert(0, HistoryRow::from_entry(entry, cached));
        self.spawn_existence_probe(false, force_probe.then_some(&key), cx);
        cx.notify();
    }

    pub fn update_metadata(&mut self, entry: HistoryEntry, cx: &mut Context<Self>) {
        let Some(row) = self.rows.iter_mut().find(|r| r.entry.id == entry.id) else {
            return;
        };
        let old_key = (row.entry.file_path.clone(), row.entry.cover_path.clone());
        let new_key = (entry.file_path.clone(), entry.cover_path.clone());
        let key_changed = old_key != new_key;
        if key_changed {
            let now = Instant::now();
            self.probe_cache.invalidate(&old_key, now);
            self.probe_cache.invalidate(&new_key, now);
            row.display_path = display_path(&entry.file_path);
            row.cover_exists = entry.cover_path.is_some();
        }
        row.entry.title = entry.title;
        row.entry.author = entry.author;
        row.entry.file_path = entry.file_path;
        row.entry.cover_path = entry.cover_path;
        if key_changed {
            self.spawn_existence_probe(false, Some(&new_key), cx);
        }
        cx.notify();
    }

    pub fn update_progress(
        &mut self,
        book_id: i64,
        fraction: f64,
        chapter_title: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(row) = self.rows.iter_mut().find(|r| r.entry.id == book_id) {
            let chapter_changed = chapter_title
                .as_deref()
                .is_some_and(|next| row.entry.chapter_title.as_deref() != Some(next));
            let frac_changed = (row.entry.fraction - fraction).abs() > 1e-4;
            if frac_changed {
                row.entry.fraction = fraction;
            }
            if chapter_changed {
                row.entry.chapter_title = chapter_title;
            }
            if frac_changed || chapter_changed {
                cx.notify();
            }
        }
    }

    pub fn set_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.error = error;
        cx.notify();
    }

    fn open_entry(&mut self, entry: HistoryEntry, cx: &mut Context<Self>) {
        self.error = None;
        cx.notify();
        if activate_open_book_by_id(entry.id, cx) {
            return;
        }
        let path = entry.file_path;
        let app: &mut App = cx;
        app.defer(move |cx| {
            open_book_paths(vec![path], false, cx);
        });
    }

    fn relocate_entry(&mut self, id: i64, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let result = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("重新定位电子书".into()),
        });
        let bg = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            let Ok(Ok(Some(paths))) = result.await else {
                return;
            };
            let Some(path) = paths.into_iter().find(|p| is_supported_book_path(p)) else {
                return;
            };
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
                let outcome = prepared.and_then(|(file_hash, parsed)| {
                    let entry = store.relocate_entry_with_hash(id, &path, &file_hash, &parsed)?;
                    open_reader_for_entry(entry.clone(), false, cx)?;
                    Ok(entry)
                });
                if let Some(view) = view.upgrade() {
                    view.update(cx, |this, cx| match outcome {
                        Ok(entry) => {
                            this.error = None;
                            this.upsert_entry(entry, true, cx);
                        }
                        Err(error) => {
                            this.error = Some(error.to_string());
                            this.reload(true, cx);
                        }
                    });
                }
            });
        })
        .detach();
    }

    fn remove_entry(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Err(error) = self.store.remove_history(id) {
            self.error = Some(format!("移出历史失败：{error}"));
        } else {
            self.error = None;
            cx.global_mut::<AppState>().open_books.remove(id);
            if let Some(idx) = self.rows.iter().position(|r| r.entry.id == id) {
                let removed = self.rows.remove(idx);
                let key = (removed.entry.file_path, removed.entry.cover_path);
                self.probe_cache.invalidate(&key, Instant::now());
            }
        }
        cx.notify();
    }

    fn render_row(&self, row: &HistoryRow, cx: &mut Context<Self>) -> AnyElement {
        let entry = &row.entry;
        let id = entry.id;
        let exists = row.file_exists;
        let cover_path = row
            .cover_exists
            .then(|| entry.cover_path.clone())
            .flatten();
        let open_target = entry.clone();
        let reveal_path = entry.file_path.clone();
        let frac = entry.fraction.clamp(0.0, 1.0);
        let percent = (frac * 100.0).round() as u32;
        let fill_px = (frac * 56.0)
            .round()
            .max(if frac > 0.0 { 3.0 } else { 0.0 }) as f32;
        let chapter_label = entry
            .chapter_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let location_text = row.display_path.clone();
        let time_text = row.short_time.clone();

        div()
            .pb_2()
            .w_full()
            .child(
                h_flex()
                    .id(("history", id as usize))
                    .px_3()
                    .py(px(10.))
                    .gap_3()
                    .rounded_xl()
                    .bg(rgb(0xffffff))
                    .border_1()
                    .border_color(rgb(0xebe8e2))
                    .hover(|s| s.bg(rgb(0xfdfcfa)).border_color(rgb(0xd6d1c7)))
                    .cursor_pointer()
                    .items_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if activate_open_book_by_id(id, cx) {
                            this.error = None;
                            cx.notify();
                        } else if exists {
                            this.open_entry(open_target.clone(), cx);
                        } else {
                            this.relocate_entry(id, cx);
                        }
                    }))
                    .child(if let Some(path) = cover_path {
                        div()
                            .w(px(46.))
                            .h(px(64.))
                            .flex_shrink_0()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(0xe8e4dc))
                            .overflow_hidden()
                            .child(img(path).size_full().object_fit(ObjectFit::Cover))
                            .into_any_element()
                    } else {
                        div()
                            .w(px(46.))
                            .h(px(64.))
                            .flex_shrink_0()
                            .rounded_md()
                            .bg(rgb(0xf2e6d8))
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0x9a6b3f))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                entry
                                    .title
                                    .chars()
                                    .next()
                                    .unwrap_or('书')
                                    .to_string(),
                            )
                            .into_any_element()
                    })
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_baseline()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(0x1d1d1f))
                                            .child(entry.title.clone()),
                                    )
                                    .when(!entry.author.is_empty(), |row| {
                                        row.child(
                                            div()
                                                .flex_shrink_0()
                                                .max_w(px(140.))
                                                .truncate()
                                                .text_xs()
                                                .text_color(rgb(0x86868b))
                                                .child(entry.author.clone()),
                                        )
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .w(px(56.))
                                            .h(px(4.))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(rgb(0xebe8e2))
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .h_full()
                                                    .w(px(fill_px))
                                                    .rounded_full()
                                                    .bg(rgb(0xd96b27)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(0x6e6e73))
                                            .child(format!("{percent}%")),
                                    )
                                    .when_some(chapter_label, |row, chapter| {
                                        row.child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_xs()
                                                .text_color(rgb(0x86868b))
                                                .child(format!("· {chapter}")),
                                        )
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .min_w_0()
                                    .child(if exists {
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_ellipsis_middle()
                                            .text_xs()
                                            .text_color(rgb(0x98989d))
                                            .child(location_text)
                                            .into_any_element()
                                    } else {
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .text_color(rgb(0xb45309))
                                            .child(format!("文件已移动 · {location_text}"))
                                            .into_any_element()
                                    })
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_xs()
                                            .text_color(rgb(0xa1a1a6))
                                            .child(time_text),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .flex_shrink_0()
                            .items_center()
                            .when(exists, |actions| {
                                actions.child(
                                    div()
                                        .id(("reveal", id as usize))
                                        .px_2()
                                        .py(px(4.))
                                        .rounded_md()
                                        .text_xs()
                                        .text_color(rgb(0x86868b))
                                        .hover(|s| {
                                            s.bg(rgb(0xf0eee9)).text_color(rgb(0x1d1d1f))
                                        })
                                        .cursor_pointer()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            cx.reveal_path(&reveal_path);
                                        })
                                        .child("Finder"),
                                )
                            })
                            .when(!exists, |actions| {
                                actions.child(
                                    div()
                                        .id(("relocate", id as usize))
                                        .px_2()
                                        .py(px(4.))
                                        .rounded_md()
                                        .bg(rgb(0xfef3c7))
                                        .hover(|s| s.bg(rgb(0xfde68a)))
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(0xb45309))
                                        .cursor_pointer()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.relocate_entry(id, cx);
                                        }))
                                        .child("重新定位"),
                                )
                            })
                            .child(
                                div()
                                    .id(("remove", id as usize))
                                    .w(px(26.))
                                    .h(px(26.))
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_sm()
                                    .text_color(rgb(0xa1a1a6))
                                    .hover(|s| {
                                        s.bg(rgb(0xfee2e2)).text_color(rgb(0xdc2626))
                                    })
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.remove_entry(id, cx);
                                    }))
                                    .child("×"),
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl Render for HistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.rows.len();
        v_flex()
            .size_full()
            .bg(rgb(0xf7f6f3))
            .text_color(rgb(0x1d1d1f))
            .on_drop(|paths: &ExternalPaths, _, cx| {
                let paths = paths.paths().to_vec();
                cx.defer(move |cx| open_book_paths(paths, false, cx));
            })
            .when(!window.is_fullscreen(), |this| {
                this.child(
                    div()
                        .h(px(34.))
                        .w_full()
                        .flex_shrink_0()
                        .window_control_area(WindowControlArea::Drag)
                        .on_mouse_down(MouseButton::Left, |event, window, _| {
                            if event.click_count == 2 {
                                window.titlebar_double_click();
                            } else {
                                window.start_window_move();
                            }
                        }),
                )
            })
            .child(
                v_flex()
                    .flex_1()
                    .w_full()
                    .max_w(px(740.))
                    .mx_auto()
                    .px_6()
                    .pb_5()
                    .gap_4()
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("最近阅读"),
                                    )
                                    .when(count > 0, |row| {
                                        row.child(
                                            div()
                                                .px_2()
                                                .py(px(2.))
                                                .rounded_full()
                                                .bg(rgb(0xeae7e1))
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(0x6e6e73))
                                                .child(count.to_string()),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .id("open-epub")
                                    .px_3()
                                    .py(px(6.))
                                    .rounded_lg()
                                    .bg(rgb(0x1d1d1f))
                                    .hover(|s| s.bg(rgb(0x3a3a3c)))
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(|_, _, cx| prompt_open_books(cx))
                                    .child("打开电子书"),
                            ),
                    )
                    .when_some(self.error.clone(), |this, error| {
                        this.child(
                            h_flex()
                                .px_3()
                                .py_2()
                                .gap_3()
                                .rounded_lg()
                                .bg(rgb(0xfef2f2))
                                .border_1()
                                .border_color(rgb(0xfecaca))
                                .text_xs()
                                .text_color(rgb(0x991b1b))
                                .justify_between()
                                .items_center()
                                .child(div().flex_1().min_w_0().child(error))
                                .child(
                                    div()
                                        .id("dismiss-error")
                                        .px_2()
                                        .py(px(2.))
                                        .rounded_md()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rgb(0xfee2e2)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_error(None, cx)
                                        }))
                                        .child("×"),
                                ),
                        )
                    })
                    .child(if self.rows.is_empty() {
                        v_flex()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .rounded_xl()
                            .bg(rgb(0xffffff))
                            .border_1()
                            .border_dashed()
                            .border_color(rgb(0xd8d3c9))
                            .p_8()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(44.))
                                    .h(px(44.))
                                    .mb_1()
                                    .rounded_xl()
                                    .bg(rgb(0xfef3eb))
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xd96b27))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child("书"),
                            )
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("还没有阅读记录"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(0x86868b))
                                    .child("将电子书拖到这里，或点击右上角“打开电子书”（⌘O）"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(0xa1a1a6))
                                    .child("支持 EPUB · AZW3 · MOBI · CBZ · FB2"),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .relative()
                            .flex_1()
                            .w_full()
                            .overflow_hidden()
                            .child(
                                uniform_list(
                                    "history-list",
                                    count,
                                    cx.processor(|this, range: Range<usize>, _, cx| {
                                        range
                                            .filter_map(|ix| {
                                                this.rows
                                                    .get(ix)
                                                    .map(|row| this.render_row(row, cx))
                                            })
                                            .collect::<Vec<_>>()
                                    }),
                                )
                                .size_full()
                                .track_scroll(&self.scroll_handle),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .right_0()
                                    .bottom_0()
                                    .w(Scrollbar::width())
                                    .child(
                                        Scrollbar::vertical(&self.scroll_handle)
                                            .viewport_from_layout(),
                                    ),
                            )
                            .into_any_element()
                    })
                    .when(count > 0, |this| {
                        this.child(
                            div()
                                .w_full()
                                .text_center()
                                .text_xs()
                                .text_color(rgb(0xa1a1a6))
                                .child("点击书目继续阅读 · 拖入 EPUB / AZW3 / MOBI / CBZ / FB2 或按 ⌘O 打开"),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{ProbeCache, run_probe_batch};
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
        time::{Duration, Instant},
    };

    #[test]
    fn probe_cache_respects_ttl_and_invalidates_on_path_or_cover_change() {
        let mut cache = ProbeCache::new(Duration::from_secs(30));
        let t0 = Instant::now();
        let key_a = (
            PathBuf::from("/books/a.epub"),
            Some(PathBuf::from("/covers/a.jpg")),
        );
        assert!(cache.insert_if_newer(key_a.clone(), true, true, t0));

        // Within 30s TTL: cache hit
        assert_eq!(
            cache.get_fresh(&key_a, t0 + Duration::from_secs(29)),
            Some((true, true))
        );
        // After 30s TTL: cache miss
        assert_eq!(cache.get_fresh(&key_a, t0 + Duration::from_secs(30)), None);

        // File path change (e.g. relocated) or cover path change: immediate miss
        let moved_file = (
            PathBuf::from("/books/moved/a.epub"),
            Some(PathBuf::from("/covers/a.jpg")),
        );
        let changed_cover = (
            PathBuf::from("/books/a.epub"),
            Some(PathBuf::from("/covers/a-new.jpg")),
        );
        assert_eq!(cache.get_fresh(&moved_file, t0 + Duration::from_secs(1)), None);
        assert_eq!(
            cache.get_fresh(&changed_cover, t0 + Duration::from_secs(1)),
            None
        );

        // Explicit invalidation blocks older in-flight results from overwriting,
        // while allowing newer results (and completed results for other keys).
        let t1 = t0 + Duration::from_secs(2);
        cache.invalidate(&key_a, t1);
        assert_eq!(cache.get_fresh(&key_a, t1 + Duration::from_secs(1)), None);
        assert!(!cache.insert_if_newer(key_a.clone(), true, true, t0 + Duration::from_secs(1)));
        assert!(cache.insert_if_newer(key_a.clone(), false, true, t1 + Duration::from_secs(1)));
        assert_eq!(
            cache.get_fresh(&key_a, t1 + Duration::from_secs(2)),
            Some((false, true))
        );
    }

    #[test]
    fn probe_batch_stops_subsequent_items_when_cancelled() {
        let cancel = AtomicBool::new(false);
        let calls = AtomicUsize::new(0);
        let targets = vec![
            (1, PathBuf::from("/books/1.epub"), None),
            (2, PathBuf::from("/books/2.epub"), None),
            (3, PathBuf::from("/books/3.epub"), None),
        ];

        let results = run_probe_batch(targets, &cancel, |_, _| {
            let n = calls.fetch_add(1, Ordering::Relaxed) + 1;
            if n == 1 {
                cancel.store(true, Ordering::Relaxed);
            }
            (true, false)
        });

        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, 1);
    }

    #[test]
    fn probe_started_earlier_cannot_overwrite_newer_probe_that_finished_first() {
        let cancel = AtomicBool::new(false);
        let key = (
            PathBuf::from("/books/raced.epub"),
            Some(PathBuf::from("/covers/raced.jpg")),
        );
        let mut cache = ProbeCache::new(Duration::from_secs(30));

        // Simulate old probe starting first, stalling while a newer probe completes,
        // and then finishing last.
        let mut newer_outcome = None;
        let old_results = run_probe_batch(
            vec![(1, key.0.clone(), key.1.clone())],
            &cancel,
            |_, _| {
                std::thread::sleep(Duration::from_millis(5));
                let newer_cancel = AtomicBool::new(false);
                let mut newer = run_probe_batch(
                    vec![(1, key.0.clone(), key.1.clone())],
                    &newer_cancel,
                    |_, _| (false, true),
                );
                newer_outcome = newer.pop();
                std::thread::sleep(Duration::from_millis(5));
                (true, true)
            },
        );

        let newer = newer_outcome.expect("newer probe outcome");
        let older = old_results.into_iter().next().expect("older probe outcome");
        assert!(older.probed_at < newer.probed_at);

        assert!(cache.insert_if_newer(
            key.clone(),
            newer.file_exists,
            newer.cover_exists,
            newer.probed_at,
        ));
        assert!(!cache.insert_if_newer(
            key.clone(),
            older.file_exists,
            older.cover_exists,
            older.probed_at,
        ));
        assert_eq!(cache.get_any(&key), Some((false, true)));
    }
}
