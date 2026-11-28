//! Baixa e decodifica capas em threads de fundo; o resultado volta para a UI pelo callback.
use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::{
    collections::HashMap,
    io::Read,
    sync::{Arc, LazyLock, Mutex, mpsc},
    thread,
    time::Duration,
};

static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build());

/// Pixels decodificados + cor de destaque (RGB) para os cabecalhos.
pub type Cover = (SharedPixelBuffer<Rgba8Pixel>, [u8; 3]);
type Cache = Arc<Mutex<HashMap<String, Cover>>>;

#[derive(Clone)]
pub struct Covers {
    tx: mpsc::Sender<String>,
}

fn rgb_to_hsl([r, g, b]: [u8; 3]) -> (f32, f32, f32) {
    let (r, g, b) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r { ((g - b) / d).rem_euclid(6.0) } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    (h * 60.0, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    [r, g, b].map(|v| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// Cor media da imagem reduzida a 16x16, sem pretos/brancos, ajustada para um tom medio-escuro.
pub fn dominant(img: &image::RgbaImage) -> [u8; 3] {
    let small = image::imageops::thumbnail(img, 16, 16);
    let (mut sum, mut n) = ([0u32; 3], 0u32);
    for p in small.pixels() {
        let [r, g, b, _] = p.0;
        let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
        if hi < 30 || lo > 225 {
            continue;
        }
        for (acc, v) in sum.iter_mut().zip([r, g, b]) {
            *acc += v as u32;
        }
        n += 1;
    }
    if n == 0 {
        return [64, 64, 64];
    }
    let (h, s, l) = rgb_to_hsl(sum.map(|v| (v / n) as u8));
    let s = if s < 0.1 { s } else { s.clamp(0.3, 0.7) };
    hsl_to_rgb(h, s, l.clamp(0.25, 0.4))
}

fn fetch(url: &str) -> Option<Cover> {
    if !url.starts_with("https://") {
        return None;
    }
    let mut bytes = Vec::new();
    AGENT.get(url).call().ok()?.into_reader().take(5_000_000).read_to_end(&mut bytes).ok()?;
    // Imagem corrompida nao pode derrubar a thread de trabalho.
    let img = std::panic::catch_unwind(|| image::load_from_memory(&bytes).map(|i| i.into_rgba8())).ok()?.ok()?;
    let color = dominant(&img);
    Some((SharedPixelBuffer::clone_from_slice(img.as_raw(), img.width(), img.height()), color))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dominant_is_mid_dark_and_skips_black() {
        let mut img = image::RgbaImage::from_pixel(32, 32, image::Rgba([0, 0, 0, 255]));
        for x in 0..32 {
            for y in 0..16 {
                img.put_pixel(x, y, image::Rgba([220, 30, 30, 255]));
            }
        }
        let [r, g, b] = dominant(&img);
        assert!(r > g && r > b, "should stay red: {r},{g},{b}");
        let (_, _, l) = rgb_to_hsl([r, g, b]);
        assert!((0.24..=0.41).contains(&l), "lightness {l}");
    }

    #[test]
    fn all_black_falls_back_to_grey() {
        assert_eq!(dominant(&image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 0, 0, 255]))), [64, 64, 64]);
    }
}

impl Covers {
    /// `on_ready(url, pixels)` roda numa thread de fundo; quem chama despacha para a UI.
    pub fn start(on_ready: impl Fn(String, Cover) + Send + Sync + 'static) -> Self {
        let (tx, rx) = mpsc::channel::<String>();
        let rx = Arc::new(Mutex::new(rx));
        let cache: Cache = Arc::default();
        let on_ready: Arc<dyn Fn(String, Cover) + Send + Sync> = Arc::new(on_ready);
        for _ in 0..3 {
            let (rx, cache, on_ready) = (rx.clone(), cache.clone(), on_ready.clone());
            thread::spawn(move || {
                // O lock so segura enquanto espera o proximo pedido; o download roda fora dele.
                while let Ok(url) = { let r = rx.lock().unwrap(); r.recv() } {
                    let hit = cache.lock().unwrap().get(&url).cloned();
                    let Some(cover) = hit.or_else(|| fetch(&url)) else { continue };
                    cache.lock().unwrap().insert(url.clone(), cover.clone());
                    on_ready(url, cover);
                }
            });
        }
        Covers { tx }
    }

    pub fn request(&self, url: &str) {
        if !url.is_empty() {
            let _ = self.tx.send(url.to_owned());
        }
    }
}
