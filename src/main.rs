#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod photos;
#[cfg(test)]
mod tests;

use chrono::{DateTime, Local};
use eframe::egui;
use photos::{Photos, Size, Slot};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize, Clone)]
struct Entry {
    id: u64,
    title: String,
    body: String,
    tags: Vec<String>,
    /// Насколько хорошо я это знаю: 1..=5
    confidence: u8,
    created: i64,
    updated: i64,
    /// Раздел из sections.json, None — «Без раздела»
    #[serde(default)]
    section: Option<u64>,
    /// Имена файлов в папке photos
    #[serde(default)]
    photos: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Section {
    id: u64,
    name: String,
    #[serde(default)]
    collapsed: bool,
}

fn data_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ZnaniyaDnevnik")
}

fn fmt_ts(ts: i64) -> String {
    DateTime::from_timestamp(ts, 0)
        .map(|d| d.with_timezone(&Local).format("%d.%m.%Y %H:%M").to_string())
        .unwrap_or_default()
}

fn parse_tags(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in s.split(',') {
        let t = t.trim().trim_start_matches('#').to_lowercase();
        if !t.is_empty() && !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// Прочитать список из JSON. Если файл не читается, отложить его копию, чтобы
/// следующее сохранение не затёрло записи.
fn load_list<T: DeserializeOwned>(path: &Path, problems: &mut Vec<String>) -> Vec<T> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(_) => String::new(),
    };
    serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_else(|_| {
        let copy = path.with_extension(format!("broken-{}.json", Local::now().timestamp()));
        let _ = std::fs::copy(path, &copy);
        problems.push(format!("Файл не прочитался, его копия: {}", copy.display()));
        Vec::new()
    })
}

fn save_list<T: Serialize>(path: &Path, list: &[T]) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(list)?)?;
    std::fs::rename(&tmp, path)
}

/// Строка в списке слева.
struct Row {
    id: u64,
    title: String,
    updated: i64,
    confidence: u8,
    section: Option<u64>,
}

/// Что сделать со списком после отрисовки.
enum Act {
    Select(u64),
    NewEntry(Option<u64>),
    MoveEntry(u64, Option<u64>),
    Toggle(u64),
    Rename(u64),
    FinishRename { save: bool },
    Shift(u64, isize),
    DeleteSection(u64),
}

/// Запись, которую тащат мышкой в другой раздел.
struct DraggedEntry(u64);

struct RemovedPhoto {
    entry: u64,
    index: usize,
    name: String,
}

struct DiaryApp {
    dir: PathBuf,
    entries: Vec<Entry>,
    sections: Vec<Section>,
    photos: Photos,
    selected: Option<u64>,
    search: String,
    tag_filter: Option<String>,
    tags_buf: String,
    buf_for: Option<u64>,
    confirm_delete: bool,
    /// Раздел, который сейчас переименовывают, и текст в поле
    renaming: Option<(u64, String)>,
    /// Номер фото, открытого на весь экран
    viewer: Option<usize>,
    notice: Option<String>,
    undo_photo: Option<RemovedPhoto>,
    /// За это нажатие Ctrl+V уже что-то вставилось
    pasted: bool,
    dirty: bool,
    last_save: Instant,
}

impl DiaryApp {
    fn new(cc: &eframe::CreationContext<'_>, dir: PathBuf) -> Self {
        let mut style = (*cc.egui_ctx.global_style()).clone();
        for (ts, font) in style.text_styles.iter_mut() {
            match ts {
                egui::TextStyle::Body | egui::TextStyle::Button => font.size = 16.0,
                egui::TextStyle::Heading => font.size = 24.0,
                egui::TextStyle::Monospace => font.size = 15.0,
                _ => {}
            }
        }
        cc.egui_ctx.set_global_style(style);

        let _ = std::fs::create_dir_all(&dir);
        let mut problems = Vec::new();
        let entries: Vec<Entry> = load_list(&dir.join("entries.json"), &mut problems);
        let sections: Vec<Section> = load_list(&dir.join("sections.json"), &mut problems);
        let selected = entries.iter().max_by_key(|e| e.updated).map(|e| e.id);
        Self {
            photos: Photos::new(&cc.egui_ctx, dir.join("photos")),
            dir,
            entries,
            sections,
            selected,
            search: String::new(),
            tag_filter: None,
            tags_buf: String::new(),
            buf_for: None,
            confirm_delete: false,
            renaming: None,
            viewer: None,
            notice: (!problems.is_empty()).then(|| problems.join("\n")),
            undo_photo: None,
            pasted: false,
            dirty: false,
            last_save: Instant::now(),
        }
    }

    fn save(&mut self) {
        let result = save_list(&self.dir.join("sections.json"), &self.sections)
            .and_then(|()| save_list(&self.dir.join("entries.json"), &self.entries));
        match result {
            Ok(()) => self.dirty = false,
            // dirty остаётся: попробуем ещё раз
            Err(e) => self.notice = Some(format!("Не удалось сохранить: {e}")),
        }
        self.last_save = Instant::now();
    }

    fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    fn select(&mut self, id: Option<u64>) {
        self.selected = id;
        self.confirm_delete = false;
        self.viewer = None;
    }

    /// Раздел записи, если он существует.
    fn section_of(&self, e: &Entry) -> Option<u64> {
        e.section
            .filter(|id| self.sections.iter().any(|s| s.id == *id))
    }

    fn selected_section(&self) -> Option<u64> {
        let e = self.entries.iter().find(|e| Some(e.id) == self.selected)?;
        self.section_of(e)
    }

    fn new_entry(&mut self, section: Option<u64>) {
        let now = Local::now().timestamp();
        let id = self.entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        self.entries.push(Entry {
            id,
            title: String::new(),
            body: String::new(),
            tags: self.tag_filter.iter().cloned().collect(),
            confidence: 3,
            created: now,
            updated: now,
            section,
            photos: Vec::new(),
        });
        if let Some(s) = self.sections.iter_mut().find(|s| Some(s.id) == section) {
            s.collapsed = false;
        }
        self.select(Some(id));
        self.mark_dirty();
    }

    fn new_section(&mut self) {
        let id = self.sections.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        self.sections.push(Section {
            id,
            name: "Новый раздел".to_owned(),
            collapsed: false,
        });
        self.renaming = Some((id, String::new()));
        self.mark_dirty();
    }

    fn apply(&mut self, act: Act) {
        match act {
            Act::Select(id) => self.select(Some(id)),
            Act::NewEntry(section) => self.new_entry(section),
            Act::MoveEntry(id, section) => {
                if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
                    e.section = section;
                }
                self.mark_dirty();
            }
            Act::Toggle(id) => {
                if let Some(s) = self.sections.iter_mut().find(|s| s.id == id) {
                    s.collapsed = !s.collapsed;
                }
                self.mark_dirty();
            }
            Act::Rename(id) => {
                if let Some(s) = self.sections.iter().find(|s| s.id == id) {
                    self.renaming = Some((id, s.name.clone()));
                }
            }
            Act::FinishRename { save } => {
                if let Some((id, name)) = self.renaming.take()
                    && save
                    && !name.trim().is_empty()
                    && let Some(s) = self.sections.iter_mut().find(|s| s.id == id)
                {
                    s.name = name.trim().to_owned();
                    self.mark_dirty();
                }
            }
            Act::Shift(id, by) => {
                if let Some(i) = self.sections.iter().position(|s| s.id == id)
                    && let Some(j) = i.checked_add_signed(by)
                    && j < self.sections.len()
                {
                    self.sections.swap(i, j);
                    self.mark_dirty();
                }
            }
            Act::DeleteSection(id) => {
                self.sections.retain(|s| s.id != id);
                for e in &mut self.entries {
                    if e.section == Some(id) {
                        e.section = None;
                    }
                }
                self.mark_dirty();
            }
        }
    }

    fn add_photos(&mut self, results: Vec<Result<String, String>>) {
        let mut errors = Vec::new();
        let mut names = Vec::new();
        for r in results {
            match r {
                Ok(name) => names.push(name),
                Err(e) => errors.push(e),
            }
        }
        if !names.is_empty() {
            if !self.entries.iter().any(|e| Some(e.id) == self.selected) {
                self.new_entry(None);
            }
            if let Some(e) = self
                .entries
                .iter_mut()
                .find(|e| Some(e.id) == self.selected)
            {
                e.photos.extend(names);
                e.updated = Local::now().timestamp();
            }
            self.mark_dirty();
        }
        self.undo_photo = None;
        self.notice = (!errors.is_empty()).then(|| errors.join("\n"));
    }

    fn add_photo_files(&mut self, paths: &[PathBuf]) {
        let results = paths.iter().map(|p| self.photos.import_file(p)).collect();
        self.add_photos(results);
    }

    fn remove_photo(&mut self, entry: u64, index: usize) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == entry)
            && index < e.photos.len()
        {
            let name = e.photos.remove(index);
            self.photos.remove(&name);
            self.notice = None;
            self.undo_photo = Some(RemovedPhoto { entry, index, name });
            self.viewer = None;
            self.mark_dirty();
        }
    }

    fn undo_remove_photo(&mut self) {
        if let Some(r) = self.undo_photo.take()
            && let Some(e) = self.entries.iter_mut().find(|e| e.id == r.entry)
        {
            self.photos.restore(&r.name);
            e.photos.insert(r.index.min(e.photos.len()), r.name);
            self.mark_dirty();
        }
    }

    /// Перетащенные файлы и Ctrl+V.
    fn handle_photo_input(&mut self, ctx: &egui::Context) {
        let (dropped, images, text_pasted, v_released) = ctx.input(|i| {
            let dropped: Vec<PathBuf> = i
                .raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_owned())
                .collect();
            let mut images = Vec::new();
            let (mut text, mut released) = (false, false);
            for ev in &i.events {
                match ev {
                    egui::Event::PasteImage(img) => images.push(img.clone()),
                    egui::Event::Paste(_) => text = true,
                    egui::Event::Key {
                        key: egui::Key::V,
                        pressed: false,
                        modifiers,
                        ..
                    } if modifiers.command => released = true,
                    _ => {}
                }
            }
            (dropped, images, text, released)
        });

        if !dropped.is_empty() {
            self.add_photo_files(&dropped);
        }
        self.pasted |= text_pasted || !images.is_empty();
        if !images.is_empty() {
            let results = images
                .iter()
                .map(|i| self.photos.import_image(i))
                .collect();
            self.add_photos(results);
        }
        if v_released && !std::mem::take(&mut self.pasted) {
            // egui не сообщает о файлах, скопированных в Проводнике, спрашиваем сами.
            let files = arboard::Clipboard::new()
                .and_then(|mut c| c.get().file_list())
                .unwrap_or_default();
            if !files.is_empty() {
                self.add_photo_files(&files);
            }
        }
    }

    fn all_tags(&self) -> Vec<(String, usize)> {
        let mut map: std::collections::BTreeMap<String, usize> = Default::default();
        for e in &self.entries {
            for t in &e.tags {
                *map.entry(t.clone()).or_default() += 1;
            }
        }
        map.into_iter().collect()
    }

    fn visible(&self) -> Vec<Row> {
        let q = self.search.trim().to_lowercase();
        let mut v: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| {
                self.tag_filter
                    .as_ref()
                    .is_none_or(|t| e.tags.contains(t))
            })
            .filter(|e| {
                q.is_empty()
                    || e.title.to_lowercase().contains(&q)
                    || e.body.to_lowercase().contains(&q)
                    || e.tags.iter().any(|t| t.contains(&q))
            })
            .collect();
        v.sort_by_key(|e| std::cmp::Reverse(e.updated));
        v.into_iter()
            .map(|e| Row {
                id: e.id,
                title: if e.title.trim().is_empty() {
                    "(без названия)".to_string()
                } else {
                    e.title.clone()
                },
                updated: e.updated,
                confidence: e.confidence,
                section: self.section_of(e),
            })
            .collect()
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let visible = self.visible();
        let tags = self.all_tags();

        ui.add_space(6.0);
        ui.heading("Дневник знаний");
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("+ Запись").clicked() {
                self.new_entry(self.selected_section());
            }
            if ui.button("+ Раздел").clicked() {
                self.new_section();
            }
            if ui
                .button("Случайная")
                .on_hover_text("Повторить что-то из старого")
                .clicked()
                && !visible.is_empty()
            {
                let n = Local::now().timestamp_subsec_nanos() as usize;
                self.select(Some(visible[n % visible.len()].id));
            }
        });
        ui.add_space(4.0);
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text("Поиск…")
                .desired_width(f32::INFINITY),
        );

        if !tags.is_empty() {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .selectable_label(self.tag_filter.is_none(), "все")
                    .clicked()
                {
                    self.tag_filter = None;
                }
                for (t, n) in &tags {
                    let on = self.tag_filter.as_ref() == Some(t);
                    if ui.selectable_label(on, format!("#{t} {n}")).clicked() {
                        self.tag_filter = if on { None } else { Some(t.clone()) };
                    }
                }
            });
        }
        ui.separator();

        egui::Panel::bottom("stats").show(ui, |ui| {
            ui.label(format!(
                "Записей: {} (показано {})",
                self.entries.len(),
                visible.len()
            ));
        });

        let mut acts = Vec::new();
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                if self.sections.is_empty() {
                    for row in &visible {
                        self.entry_row(ui, row, &mut acts);
                    }
                    return;
                }
                // При поиске показываем только разделы, где что-то нашлось.
                let filtering = !self.search.trim().is_empty() || self.tag_filter.is_some();
                let ids: Vec<Option<u64>> = self
                    .sections
                    .iter()
                    .map(|s| Some(s.id))
                    .chain([None])
                    .collect();
                for id in ids {
                    let rows: Vec<&Row> = visible.iter().filter(|r| r.section == id).collect();
                    let is_renaming = self.renaming.as_ref().is_some_and(|(r, _)| Some(*r) == id);
                    if rows.is_empty() && !is_renaming && (filtering || id.is_none()) {
                        continue;
                    }
                    self.section_block(ui, id, &rows, filtering, &mut acts);
                }
            });
        for act in acts {
            self.apply(act);
        }

        if let Some(d) = egui::DragAndDrop::payload::<DraggedEntry>(ui.ctx())
            && let Some(row) = visible.iter().find(|r| r.id == d.0)
            && let Some(pos) = ui.ctx().pointer_latest_pos()
        {
            egui::Area::new(egui::Id::unique("dragged_entry"))
                .order(egui::Order::Tooltip)
                .fixed_pos(pos + egui::vec2(14.0, 10.0))
                .interactable(false)
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(&row.title));
                });
        }
    }

    /// Раздел: заголовок и его записи. id == None — «Без раздела».
    fn section_block(
        &mut self,
        ui: &mut egui::Ui,
        id: Option<u64>,
        rows: &[&Row],
        filtering: bool,
        acts: &mut Vec<Act>,
    ) {
        let section = self.sections.iter().find(|s| Some(s.id) == id).cloned();
        let open = filtering || !section.as_ref().is_some_and(|s| s.collapsed);

        let block = ui.push_id(("section", id), |ui| {
            ui.add_space(4.0);
            match (&section, &mut self.renaming) {
                (Some(s), Some((rid, buf))) if *rid == s.id => {
                    let r = ui.add(
                        egui::TextEdit::singleline(buf)
                            .id(egui::Id::unique(("rename", s.id)))
                            .hint_text("Название раздела")
                            .desired_width(f32::INFINITY),
                    );
                    if r.lost_focus() {
                        let cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
                        acts.push(Act::FinishRename { save: !cancel });
                    } else if !r.has_focus() {
                        r.request_focus();
                    }
                }
                _ => section_header(ui, section.as_ref(), open, rows.len(), acts),
            }
            if open {
                for row in rows {
                    self.entry_row(ui, row, acts);
                }
                if rows.is_empty() {
                    ui.weak("   Пусто. Перетащи сюда запись");
                }
            }
        });

        // Перетащили запись в этот раздел
        let ctx = ui.ctx().clone();
        let rect = block.response.rect.intersect(ui.clip_rect());
        if let Some(pos) = ctx.pointer_latest_pos()
            && rect.contains(pos)
            && let Some(d) = egui::DragAndDrop::payload::<DraggedEntry>(&ctx)
            && self
                .entries
                .iter()
                .any(|e| e.id == d.0 && self.section_of(e) != id)
        {
            ui.painter().rect_stroke(
                rect,
                4.0,
                ui.visuals().selection.stroke,
                egui::StrokeKind::Inside,
            );
            if ctx.input(|i| i.pointer.any_released()) {
                egui::DragAndDrop::clear_payload(&ctx);
                acts.push(Act::MoveEntry(d.0, id));
            }
        }
    }

    fn entry_row(&self, ui: &mut egui::Ui, row: &Row, acts: &mut Vec<Act>) {
        let sel = self.selected == Some(row.id);
        let text = format!(
            "{}\n{}  {}",
            row.title,
            fmt_ts(row.updated),
            stars(row.confidence)
        );
        let r = ui
            .horizontal(|ui| {
                if !self.sections.is_empty() {
                    ui.add_space(12.0);
                }
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                    ui.add(
                        egui::Button::selectable(sel, text)
                            .wrap()
                            .sense(egui::Sense::click_and_drag()),
                    )
                })
                .inner
            })
            .inner;
        if r.clicked() {
            acts.push(Act::Select(row.id));
        }
        if self.sections.is_empty() {
            return;
        }
        r.dnd_set_drag_payload(DraggedEntry(row.id));
        r.context_menu(|ui| {
            ui.weak("Переместить в раздел");
            for s in &self.sections {
                if ui
                    .selectable_label(row.section == Some(s.id), &s.name)
                    .clicked()
                {
                    acts.push(Act::MoveEntry(row.id, Some(s.id)));
                    ui.close();
                }
            }
            if ui
                .selectable_label(row.section.is_none(), "Без раздела")
                .clicked()
            {
                acts.push(Act::MoveEntry(row.id, None));
                ui.close();
            }
        });
    }

    fn editor(&mut self, ui: &mut egui::Ui) {
        self.notices(ui);

        let Some(id) = self.selected else {
            self.photos.keep_only(&[]);
            ui.centered_and_justified(|ui| {
                ui.label("Выбери запись слева или создай новую");
            });
            return;
        };
        let Some(idx) = self.entries.iter().position(|e| e.id == id) else {
            self.selected = None;
            return;
        };

        if self.buf_for != Some(id) {
            self.tags_buf = self.entries[idx].tags.join(", ");
            self.buf_for = Some(id);
            self.photos.keep_only(&self.entries[idx].photos);
        }

        let mut changed = false;
        let mut moved = false;
        let mut delete = false;
        let mut pick_files = false;
        let mut remove_photo = None;
        let mut confirm = self.confirm_delete;
        let section = self.section_of(&self.entries[idx]);

        {
            let e = &mut self.entries[idx];
            ui.add_space(4.0);
            changed |= ui
                .add(
                    egui::TextEdit::singleline(&mut e.title)
                        .hint_text("Что я узнал?")
                        .font(egui::TextStyle::Heading)
                        .desired_width(f32::INFINITY),
                )
                .changed();

            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if !self.sections.is_empty() {
                    ui.label("Раздел:");
                    let name = self
                        .sections
                        .iter()
                        .find(|s| Some(s.id) == section)
                        .map_or("Без раздела", |s| s.name.as_str());
                    let mut to = section;
                    egui::ComboBox::from_id_salt("section")
                        .selected_text(name)
                        .show_ui(ui, |ui| {
                            for s in &self.sections {
                                ui.selectable_value(&mut to, Some(s.id), &s.name);
                            }
                            ui.selectable_value(&mut to, None, "Без раздела");
                        });
                    if to != section {
                        e.section = to;
                        moved = true;
                    }
                    ui.add_space(12.0);
                }
                ui.label("Теги:");
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.tags_buf)
                        .hint_text("rust, сети, привычки")
                        .desired_width(220.0),
                );
                if r.changed() {
                    e.tags = parse_tags(&self.tags_buf);
                    changed = true;
                }
                // Ползунок сам на новую строку не переходит и вылез бы за край окна.
                if ui.available_size_before_wrap().x < 250.0 {
                    ui.end_row();
                } else {
                    ui.add_space(12.0);
                }
                let label = ui.label("Знаю на:").id;
                let mut c = e.confidence as i32;
                if ui.add(egui::Slider::new(&mut c, 1..=5)).labelled_by(label).changed() {
                    e.confidence = c as u8;
                    changed = true;
                }
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                pick_files = ui
                    .button("Добавить фото")
                    .on_hover_text("Ещё можно перетащить файл в окно или нажать Ctrl+V")
                    .clicked();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if confirm {
                        if ui.button("Отмена").clicked() {
                            confirm = false;
                        }
                        if ui
                            .button(
                                egui::RichText::new("Да, удалить").color(egui::Color32::LIGHT_RED),
                            )
                            .clicked()
                        {
                            delete = true;
                        }
                    } else if ui.button("Удалить").clicked() {
                        confirm = true;
                    }
                });
            });
            ui.weak(format!(
                "Создано {} · изменено {}",
                fmt_ts(e.created),
                fmt_ts(e.updated)
            ));
            ui.separator();

            egui::ScrollArea::vertical()
                .id_salt(id)
                .auto_shrink(false)
                .show(ui, |ui| {
                    changed |= ui
                        .add(
                            egui::TextEdit::multiline(&mut e.body)
                                .hint_text("Своими словами: суть, пример, где пригодится…")
                                .desired_width(f32::INFINITY)
                                .desired_rows(if e.photos.is_empty() { 20 } else { 8 })
                                .lock_focus(true),
                        )
                        .changed();

                    if !e.photos.is_empty() {
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            for (i, name) in e.photos.iter().enumerate() {
                                match photo_thumb(ui, &mut self.photos, name, i) {
                                    Some(ThumbAct::Open) => self.viewer = Some(i),
                                    Some(ThumbAct::Remove) => remove_photo = Some(i),
                                    None => {}
                                }
                            }
                        });
                    }
                });

            if changed {
                e.updated = Local::now().timestamp();
            }
        }

        self.confirm_delete = confirm;
        if changed || moved {
            self.mark_dirty();
        }
        if let Some(i) = remove_photo {
            self.remove_photo(id, i);
        }
        if delete {
            let e = self.entries.remove(idx);
            for name in &e.photos {
                self.photos.remove(name);
            }
            self.undo_photo = None;
            self.select(None);
            self.buf_for = None;
            self.mark_dirty();
        } else if pick_files
            && let Some(files) = rfd::FileDialog::new()
                .set_title("Выбери фото")
                .add_filter("Картинки", &photos::EXTENSIONS)
                .pick_files()
        {
            self.add_photo_files(&files);
        }
    }

    fn notices(&mut self, ui: &mut egui::Ui) {
        if let Some(text) = &self.notice {
            let mut close = false;
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(ui.visuals().warn_fg_color, text);
                close = ui.button("Понятно").clicked();
            });
            if close {
                self.notice = None;
            }
        }
        if self
            .undo_photo
            .as_ref()
            .is_some_and(|r| Some(r.entry) == self.selected)
        {
            let mut undo = false;
            ui.horizontal(|ui| {
                ui.label("Фото убрано.");
                undo = ui.button("Вернуть").clicked();
            });
            if undo {
                self.undo_remove_photo();
            }
        }
    }

    /// Фото на весь экран.
    fn photo_viewer(&mut self, ctx: &egui::Context) {
        let Some(mut i) = self.viewer else { return };
        let names = self
            .entries
            .iter()
            .find(|e| Some(e.id) == self.selected)
            .map(|e| e.photos.clone())
            .unwrap_or_default();
        let Some(name) = names.get(i) else {
            self.viewer = None;
            return;
        };

        // Чтобы стрелки листали фото, а не двигали курсор в тексте.
        ctx.memory_mut(|m| {
            if let Some(f) = m.focused() {
                m.surrender_focus(f);
            }
        });

        let max = ctx.content_rect().size() * 0.94 - egui::vec2(24.0, 60.0);
        let modal = egui::Modal::new(egui::Id::unique("viewer"))
            .backdrop_color(egui::Color32::from_black_alpha(200))
            .show(ctx, |ui| {
                // Пока большая картинка грузится, показываем растянутую маленькую.
                let full = match self.photos.get(name, Size::Full) {
                    Slot::Ready(t) => Some(t.clone()),
                    _ => None,
                };
                let tex = full.or_else(|| match self.photos.get(name, Size::Thumb) {
                    Slot::Ready(t) => Some(t.clone()),
                    _ => None,
                });
                ui.vertical_centered(|ui| {
                    if let Some(tex) = tex {
                        let size = tex.resolution_vec2();
                        let k = (max.x / size.x).min(max.y / size.y);
                        ui.set_max_width((size.x * k).max(320.0));
                        ui.add(egui::Image::new(&tex).fit_to_exact_size(size * k));
                    } else {
                        ui.set_max_width(320.0);
                        ui.label("Загружаю…");
                    }
                    ui.horizontal(|ui| {
                        if ui.add_enabled(i > 0, egui::Button::new("Назад")).clicked() {
                            i -= 1;
                        }
                        ui.label(format!("{} из {}", i + 1, names.len()));
                        if ui
                            .add_enabled(i + 1 < names.len(), egui::Button::new("Дальше"))
                            .clicked()
                        {
                            i += 1;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Закрыть").clicked() {
                                ui.close();
                            }
                        });
                    });
                });
            });

        ctx.input(|inp| {
            if inp.key_pressed(egui::Key::ArrowLeft) {
                i = i.saturating_sub(1);
            }
            if inp.key_pressed(egui::Key::ArrowRight) {
                i = (i + 1).min(names.len() - 1);
            }
        });
        if modal.should_close() {
            self.viewer = None;
            self.photos.drop_full();
        } else {
            self.viewer = Some(i);
        }
    }
}

fn section_header(
    ui: &mut egui::Ui,
    section: Option<&Section>,
    open: bool,
    count: usize,
    acts: &mut Vec<Act>,
) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let id = section.map(|s| s.id);
            if let Some(s) = section {
                ui.menu_button("…", |ui| section_menu(ui, s.id, acts));
            }
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                let name = section.map_or("Без раздела", |s| s.name.as_str());
                let icon = if open { "▼" } else { "►" };
                let text = egui::RichText::new(format!("{icon} {name}  ({count})")).strong();
                let r = ui.add(egui::Button::new(text).frame(false).truncate());
                if let Some(id) = id {
                    if r.clicked() {
                        acts.push(Act::Toggle(id));
                    }
                    r.context_menu(|ui| section_menu(ui, id, acts));
                }
            });
        });
    });
}

fn section_menu(ui: &mut egui::Ui, id: u64, acts: &mut Vec<Act>) {
    let mut item = |ui: &mut egui::Ui, text: &str, act: Act| {
        if ui.button(text).clicked() {
            acts.push(act);
            ui.close();
        }
    };
    item(ui, "Новая запись здесь", Act::NewEntry(Some(id)));
    item(ui, "Переименовать", Act::Rename(id));
    item(ui, "Выше", Act::Shift(id, -1));
    item(ui, "Ниже", Act::Shift(id, 1));
    ui.separator();
    item(ui, "Удалить раздел, записи оставить", Act::DeleteSection(id));
}

enum ThumbAct {
    Open,
    Remove,
}

fn photo_thumb(
    ui: &mut egui::Ui,
    photos: &mut Photos,
    name: &str,
    index: usize,
) -> Option<ThumbAct> {
    const HEIGHT: f32 = 200.0;
    let mut act = None;
    let rect = match photos.get(name, Size::Thumb) {
        Slot::Ready(tex) => {
            let size = tex.resolution_vec2();
            let k = (HEIGHT / size.y).min(ui.max_rect().width() / size.x);
            let r = ui
                .add(
                    egui::Image::new(tex)
                        .fit_to_exact_size(size * k)
                        .corner_radius(6)
                        .alt_text(format!("Фото {}", index + 1))
                        .sense(egui::Sense::click()),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if r.clicked() {
                act = Some(ThumbAct::Open);
            }
            r.rect
        }
        other => {
            let text = match other {
                Slot::Failed(e) => format!("{name}\n{e}"),
                _ => "Загружаю…".to_owned(),
            };
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(HEIGHT, HEIGHT), egui::Sense::hover());
            ui.painter()
                .rect_filled(rect, 6.0, ui.visuals().extreme_bg_color);
            ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(8.0)))
                .weak(text);
            rect
        }
    };
    let corner = egui::Rect::from_min_size(
        rect.right_top() + egui::vec2(-32.0, 6.0),
        egui::vec2(26.0, 26.0),
    );
    if ui
        .new_child(egui::UiBuilder::new().max_rect(corner).id_salt((name, "x")))
        .add_sized(corner.size(), egui::Button::new("×"))
        .on_hover_text("Убрать фото")
        .clicked()
    {
        act = Some(ThumbAct::Remove);
    }
    act
}

fn stars(n: u8) -> String {
    let n = n.min(5) as usize;
    format!("{}{}", "●".repeat(n), "○".repeat(5 - n))
}

impl eframe::App for DiaryApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.photos.poll(&ctx);
        self.handle_photo_input(&ctx);

        egui::Panel::left("list")
            .resizable(true)
            .default_size(320.0)
            .min_size(240.0)
            .show(ui, |ui| self.sidebar(ui));
        egui::CentralPanel::default().show(ui, |ui| self.editor(ui));
        self.photo_viewer(&ctx);

        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let rect = ctx.content_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("drop_hint"),
            ));
            painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(170));
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Отпусти, чтобы добавить фото",
                egui::TextStyle::Heading.resolve(&ctx.global_style()),
                egui::Color32::WHITE,
            );
        }

        if self.dirty {
            if self.last_save.elapsed() > Duration::from_millis(800) {
                self.save();
            } else {
                ctx.request_repaint_after(Duration::from_millis(900));
            }
        }
    }

    fn on_exit(&mut self) {
        if self.dirty {
            self.save();
        }
    }
}

fn main() -> eframe::Result {
    let dir = data_dir();
    let _ = std::fs::create_dir_all(&dir);
    // Два открытых дневника затирали бы записи друг друга.
    let lock = std::fs::File::create(dir.join("app.lock"));
    if let Ok(f) = &lock
        && matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock))
    {
        rfd::MessageDialog::new()
            .set_title("Дневник знаний")
            .set_description("Дневник уже открыт в другом окне.")
            .show();
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Дневник знаний")
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
                    .expect("assets/icon.png — исправный PNG"),
            )
            .with_inner_size([1060.0, 700.0])
            .with_min_inner_size([640.0, 400.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Дневник знаний",
        options,
        Box::new(|cc| Ok(Box::new(DiaryApp::new(cc, dir)))),
    )
}
