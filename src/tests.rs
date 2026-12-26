//! Проверяют настоящее окно без экрана: клики, вставка фото, разделы.
//! Если задать DNEVNIK_SHOTS=папка, туда лягут снимки окна.

use super::*;
use egui_kittest::{Harness, kittest::Queryable};
use std::sync::Arc;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("dnevnik-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open(dir: &TempDir) -> Harness<'static, DiaryApp> {
    let dir = dir.0.clone();
    let mut h = Harness::builder()
        .with_size([1060.0, 700.0])
        .wgpu()
        // У числа рядом с ползунком egui не даёт задать подпись.
        .with_accessibility_check(false)
        // Как в настоящем окне: редкие символы берутся из шрифтов системы.
        .with_context_setup(|ctx| {
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_eframe(move |cc| DiaryApp::new(cc, dir));
    h.run_steps(3);
    h
}

fn shot(h: &mut Harness<'static, DiaryApp>, name: &str) {
    if let Some(dir) = std::env::var_os("DNEVNIK_SHOTS") {
        let img = h.render().unwrap();
        img.save(PathBuf::from(dir).join(format!("{name}.png")))
            .unwrap();
    }
}

/// Дождаться фонового потока с картинками.
fn wait_photos(h: &mut Harness<'static, DiaryApp>) {
    for _ in 0..100 {
        h.run_steps(2);
        if h.query_all_by_label("Загружаю…").next().is_none() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("фото не загрузились");
}

fn click(h: &mut Harness<'static, DiaryApp>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(4);
}

fn picture(w: u32, h: u32) -> image::RgbImage {
    image::RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, 160])
    })
}

#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

fn entry(id: u64, title: &str, section: Option<u64>) -> Entry {
    Entry {
        id,
        title: title.to_owned(),
        body: String::new(),
        tags: vec![],
        confidence: 3,
        created: 1_766_000_000,
        updated: 1_766_000_000 + id as i64,
        section,
        photos: vec![],
    }
}

/// Файл, который записала прошлая версия, без фото и разделов.
const OLD_FILE: &str = r#"[{"id":1,"title":"Старая запись","body":"текст","tags":["rust"],
    "confidence":4,"created":1766000000,"updated":1766000000}]"#;

#[test]
fn old_file_opens_and_survives_saving() {
    let dir = TempDir::new("old");
    std::fs::write(dir.0.join("entries.json"), OLD_FILE).unwrap();
    let mut h = open(&dir);
    assert_eq!(h.state().entries[0].title, "Старая запись");
    shot(&mut h, "1-old-data");
    h.state_mut().save();
    let again: Vec<Entry> = load_list(&dir.0.join("entries.json"), &mut vec![]);
    assert_eq!(again[0].body, "текст");
    assert_eq!(again[0].tags, ["rust"]);
}

#[test]
fn broken_file_is_kept() {
    let dir = TempDir::new("broken");
    std::fs::write(dir.0.join("entries.json"), "[{ сломано").unwrap();
    let h = open(&dir);
    assert!(h.state().notice.is_some());
    let kept = std::fs::read_dir(&dir.0)
        .unwrap()
        .any(|f| f.unwrap().file_name().to_string_lossy().contains("broken"));
    assert!(kept);
}

#[test]
fn photos_by_drop_and_paste() {
    let dir = TempDir::new("photos");
    std::fs::write(dir.0.join("entries.json"), OLD_FILE).unwrap();
    let src = dir.0.join("Моё фото.jpg");
    picture(3000, 2000).save(&src).unwrap();
    let text = dir.0.join("заметка.txt");
    std::fs::write(&text, "не картинка").unwrap();

    let mut h = open(&dir);
    let files = &mut h.input_mut().dropped_files;
    files.push(Arc::new(Dropped(src)));
    files.push(Arc::new(Dropped(text)));
    h.run_steps(2);
    assert_eq!(h.state().entries[0].photos.len(), 1);
    let notice = h.state().notice.clone().unwrap();
    assert!(notice.contains("заметка.txt"), "{notice}");

    let screenshot = egui::ColorImage::filled([400, 600], egui::Color32::from_rgb(200, 120, 40));
    h.event(egui::Event::PasteImage(Arc::new(screenshot)));
    h.run_steps(2);
    wait_photos(&mut h);
    let names = h.state().entries[0].photos.clone();
    assert_eq!(names.len(), 2);
    for n in &names {
        assert!(dir.0.join("photos").join(n).exists());
    }
    shot(&mut h, "2-photos");

    click(&mut h, "Фото 1");
    assert_eq!(h.state().viewer, Some(0));
    std::thread::sleep(Duration::from_millis(400));
    h.run_steps(4);
    shot(&mut h, "3-viewer");
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().viewer, Some(1));
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().viewer, None);

    // Убрать и вернуть
    h.get_all_by_label("×").next().unwrap().click();
    h.run_steps(4);
    assert_eq!(h.state().entries[0].photos, names[1..]);
    assert!(!dir.0.join("photos").join(&names[0]).exists());
    click(&mut h, "Вернуть");
    assert_eq!(h.state().entries[0].photos, names);
    assert!(dir.0.join("photos").join(&names[0]).exists());

    // После перезапуска фото на месте
    h.state_mut().save();
    drop(h);
    let mut h = open(&dir);
    assert_eq!(h.state().entries[0].photos, names);
    wait_photos(&mut h);
    assert!(h.query_by_label("Фото 2").is_some());
}

#[test]
fn photo_without_entry_creates_one() {
    let dir = TempDir::new("noentry");
    let mut h = open(&dir);
    shot(&mut h, "4-empty");
    let img = egui::ColorImage::filled([20, 20], egui::Color32::RED);
    h.event(egui::Event::PasteImage(Arc::new(img)));
    h.run_steps(2);
    assert_eq!(h.state().entries.len(), 1);
    assert_eq!(h.state().entries[0].photos.len(), 1);
}

#[test]
fn phone_photo_is_rotated() {
    let dir = TempDir::new("exif");
    let mut jpg = Vec::new();
    picture(300, 200)
        .write_to(&mut std::io::Cursor::new(&mut jpg), image::ImageFormat::Jpeg)
        .unwrap();
    // EXIF с Orientation = 6 (повернуть на 90° по часовой)
    let exif = b"\xFF\xE1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
    jpg.splice(2..2, exif.iter().copied());
    let src = dir.0.join("phone.jpg");
    std::fs::write(&src, jpg).unwrap();

    let mut photos = Photos::new(&egui::Context::default(), dir.0.join("photos"));
    let name = photos.import_file(&src).unwrap();
    let ctx = egui::Context::default();
    for _ in 0..100 {
        photos.poll(&ctx);
        if let Slot::Ready(t) = photos.get(&name, Size::Thumb) {
            assert_eq!(t.resolution(), [200, 300]);
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("не загрузилось");
}

#[test]
fn sections_work() {
    let dir = TempDir::new("sections");
    let list = [
        entry(1, "Владение в Rust", None),
        entry(2, "Подсети", None),
        entry(3, "Сон и память", None),
    ];
    save_list(&dir.0.join("entries.json"), &list).unwrap();
    let mut h = open(&dir);

    // Создать раздел и сразу назвать его
    click(&mut h, "+ Раздел");
    h.event(egui::Event::Text("Программирование".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().sections[0].name, "Программирование");
    assert!(h.state().renaming.is_none());
    click(&mut h, "+ Раздел");
    h.event(egui::Event::Text("Здоровье".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let (prog, health) = (h.state().sections[0].id, h.state().sections[1].id);

    // Перетащить запись мышкой на заголовок раздела
    let from = h.get_by_label_contains("Владение").rect().center();
    let to = h.get_by_label_contains("Программирование").rect().center();
    h.drag_at(from);
    h.run_steps(2);
    h.hover_at(from + egui::vec2(10.0, -10.0));
    h.run_steps(2);
    h.hover_at(to);
    h.run_steps(2);
    shot(&mut h, "5-dragging");
    h.drop_at(to);
    h.run_steps(3);
    assert_eq!(h.state().entries[0].section, Some(prog));
    assert_eq!(h.state().entries[1].section, None);

    h.state_mut().apply(Act::MoveEntry(2, Some(prog)));
    h.state_mut().apply(Act::MoveEntry(3, Some(health)));
    h.run_steps(3);
    shot(&mut h, "6-sections");

    // Свернуть: записи скрываются, а поиск их всё равно находит
    h.get_by_label_contains("Программирование  (2)").click();
    h.run_steps(4);
    assert!(h.query_by_label_contains("Подсети").is_none());
    h.state_mut().search = "подсети".into();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Подсети").is_some());
    assert!(h.query_by_label_contains("Здоровье  (").is_none());
    h.state_mut().search.clear();

    // Новая запись попадает в раздел открытой записи
    h.state_mut().apply(Act::Select(3));
    h.run_steps(2);
    click(&mut h, "+ Запись");
    assert_eq!(h.state().entries.last().unwrap().section, Some(health));

    // Порядок, сохранение, удаление раздела без потери записей
    h.state_mut().apply(Act::Shift(health, -1));
    h.state_mut().save();
    drop(h);
    let mut h = open(&dir);
    assert_eq!(h.state().sections[0].name, "Здоровье");
    assert!(h.state().sections[1].collapsed);
    h.state_mut().apply(Act::DeleteSection(health));
    h.run_steps(2);
    assert_eq!(h.state().entries.len(), 4);
    assert_eq!(h.state().entries[2].section, None);
}

#[test]
fn editor_fits_the_window() {
    let dir = TempDir::new("fits");
    save_list(&dir.0.join("entries.json"), &[entry(1, "Подсети", Some(1))]).unwrap();
    let section = Section {
        id: 1,
        name: "Программирование".to_owned(),
        collapsed: false,
    };
    save_list(&dir.0.join("sections.json"), &[section]).unwrap();
    let mut h = open(&dir);
    // Обычный размер окна и наименьший
    for size in [egui::vec2(1060.0, 700.0), egui::vec2(640.0, 400.0)] {
        h.set_size(size);
        h.run_steps(4);
        let right = h.get_by_label("Удалить").rect().right();
        assert!(right <= size.x, "окно {}, кнопка до {right}", size.x);
    }
}
