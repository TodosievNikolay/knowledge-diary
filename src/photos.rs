//! Фото в записях: копии лежат на диске рядом с entries.json, а картинки для
//! экрана готовит фоновый поток, чтобы окно не подвисало на больших снимках.

use chrono::Local;
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, metadata::Orientation};
use std::collections::HashMap;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

pub const EXTENSIONS: [&str; 6] = ["jpg", "jpeg", "png", "webp", "gif", "bmp"];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Size {
    Thumb,
    Full,
}

impl Size {
    fn max_side(self) -> u32 {
        match self {
            Size::Thumb => 640,
            Size::Full => 2560,
        }
    }
}

pub enum Slot {
    Loading,
    Ready(TextureHandle),
    Failed(String),
}

type Key = (String, Size);

pub struct Photos {
    dir: PathBuf,
    cache: HashMap<Key, Slot>,
    jobs: Sender<Key>,
    done: Receiver<(Key, Result<ColorImage, String>)>,
}

impl Photos {
    pub fn new(ctx: &egui::Context, dir: PathBuf) -> Self {
        let (jobs, job_rx) = channel::<Key>();
        let (done_tx, done) = channel();
        let (ctx, worker_dir) = (ctx.clone(), dir.clone());
        std::thread::spawn(move || {
            while let Ok(key) = job_rx.recv() {
                let result = load(&worker_dir.join(&key.0), key.1.max_side());
                if done_tx.send((key, result)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self {
            dir,
            cache: HashMap::new(),
            jobs,
            done,
        }
    }

    /// Забрать готовые картинки у фонового потока.
    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok((key, result)) = self.done.try_recv() {
            // Пока картинка грузилась, запись могли закрыть: тогда она не нужна.
            if let Some(slot) = self.cache.get_mut(&key) {
                *slot = match result {
                    Ok(img) => Slot::Ready(ctx.load_texture(&key.0, img, TextureOptions::LINEAR)),
                    Err(e) => Slot::Failed(e),
                };
            }
        }
    }

    pub fn get(&mut self, name: &str, size: Size) -> &Slot {
        let key = (name.to_owned(), size);
        self.cache.entry(key).or_insert_with_key(|key| {
            let _ = self.jobs.send(key.clone());
            Slot::Loading
        })
    }

    /// Освободить память от фото других записей.
    pub fn keep_only(&mut self, names: &[String]) {
        self.cache.retain(|(n, _), _| names.contains(n));
    }

    pub fn drop_full(&mut self) {
        self.cache.retain(|(_, s), _| *s != Size::Full);
    }

    /// Скопировать файл в дневник. Возвращает имя копии.
    pub fn import_file(&self, path: &Path) -> Result<String, String> {
        let shown = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let bytes = std::fs::read(path).map_err(|e| format!("{shown}: не прочитать ({e})"))?;
        let ext = match image::guess_format(&bytes) {
            Ok(ImageFormat::Jpeg) => "jpg",
            Ok(ImageFormat::Png) => "png",
            Ok(ImageFormat::WebP) => "webp",
            Ok(ImageFormat::Gif) => "gif",
            Ok(ImageFormat::Bmp) => "bmp",
            _ => {
                return Err(format!(
                    "{shown}: не подходит, нужен JPG, PNG, WebP, GIF или BMP"
                ));
            }
        };
        ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(|e| e.to_string())
            .and_then(|r| r.into_dimensions().map_err(|e| e.to_string()))
            .map_err(|_| format!("{shown}: файл повреждён"))?;
        self.store(&bytes, ext)
    }

    /// Сохранить картинку из буфера обмена.
    pub fn import_image(&self, img: &ColorImage) -> Result<String, String> {
        let [w, h] = img.resolution();
        let rgba: Vec<u8> = img
            .pixels()
            .iter()
            .flat_map(|c| c.to_srgba_unmultiplied())
            .collect();
        let buf = image::RgbaImage::from_raw(w as u32, h as u32, rgba)
            .ok_or("картинка в буфере повреждена")?;
        let mut png = Vec::new();
        buf.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .map_err(|e| format!("не удалось сохранить картинку: {e}"))?;
        self.store(&png, "png")
    }

    fn store(&self, bytes: &[u8], ext: &str) -> Result<String, String> {
        let err = |e: std::io::Error| format!("не удалось сохранить фото: {e}");
        std::fs::create_dir_all(&self.dir).map_err(err)?;
        let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
        for n in 1.. {
            let name = format!("{stamp}-{n}.{ext}");
            if self.removed_dir().join(&name).exists() {
                continue;
            }
            // create_new: никогда не перезаписать уже сохранённое фото.
            match std::fs::File::create_new(self.dir.join(&name)) {
                Ok(mut f) => {
                    if let Err(e) = f.write_all(bytes) {
                        drop(f);
                        let _ = std::fs::remove_file(self.dir.join(&name));
                        return Err(err(e));
                    }
                    return Ok(name);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(err(e)),
            }
        }
        unreachable!()
    }

    fn removed_dir(&self) -> PathBuf {
        self.dir.join("removed")
    }

    /// Убранные фото не стираются, а переезжают в папку removed.
    pub fn remove(&mut self, name: &str) {
        self.cache.retain(|(n, _), _| n != name);
        let _ = std::fs::create_dir_all(self.removed_dir());
        let _ = std::fs::rename(self.dir.join(name), self.removed_dir().join(name));
    }

    pub fn restore(&mut self, name: &str) {
        self.cache.retain(|(n, _), _| n != name);
        let _ = std::fs::rename(self.removed_dir().join(name), self.dir.join(name));
    }
}

fn load(path: &Path, max_side: u32) -> Result<ColorImage, String> {
    let reader = ImageReader::open(path).map_err(|_| "файл не найден".to_owned())?;
    let decode = || -> image::ImageResult<DynamicImage> {
        let mut decoder = reader.with_guessed_format()?.into_decoder()?;
        // Телефон пишет снимок боком и отдельно указывает, как его повернуть.
        let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        let mut img = DynamicImage::from_decoder(decoder)?;
        if img.width().max(img.height()) > max_side {
            img = img.thumbnail(max_side, max_side);
        }
        img.apply_orientation(orientation);
        Ok(img)
    };
    let img = decode()
        .map_err(|_| "не удалось открыть".to_owned())?
        .into_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Ok(ColorImage::from_rgba_unmultiplied(size, img.as_raw()))
}
