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

type Cache = Arc<Mutex<HashMap<String, SharedPixelBuffer<Rgba8Pixel>>>>;

#[derive(Clone)]
pub struct Covers {
    tx: mpsc::Sender<String>,
    cache: Cache,
    on_ready: Arc<dyn Fn(String, SharedPixelBuffer<Rgba8Pixel>) + Send + Sync>,
}

fn fetch(url: &str) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    if !url.starts_with("https://") {
        return None;
    }
    let mut bytes = Vec::new();
    AGENT.get(url).call().ok()?.into_reader().take(5_000_000).read_to_end(&mut bytes).ok()?;
    // Imagem corrompida nao pode derrubar a thread de trabalho.
    let img = std::panic::catch_unwind(|| image::load_from_memory(&bytes).map(|i| i.into_rgba8())).ok()?.ok()?;
    Some(SharedPixelBuffer::clone_from_slice(img.as_raw(), img.width(), img.height()))
}

impl Covers {
    /// `on_ready(url, pixels)` roda numa thread de fundo; quem chama despacha para a UI.
    pub fn start(on_ready: impl Fn(String, SharedPixelBuffer<Rgba8Pixel>) + Send + Sync + 'static) -> Self {
        let (tx, rx) = mpsc::channel::<String>();
        let rx = Arc::new(Mutex::new(rx));
        let cache: Cache = Arc::default();
        let on_ready: Arc<dyn Fn(String, SharedPixelBuffer<Rgba8Pixel>) + Send + Sync> = Arc::new(on_ready);
        for _ in 0..3 {
            let (rx, cache, on_ready) = (rx.clone(), cache.clone(), on_ready.clone());
            thread::spawn(move || {
                // O lock so segura enquanto espera o proximo pedido; o download roda fora dele.
                while let Ok(url) = { let r = rx.lock().unwrap(); r.recv() } {
                    let hit = cache.lock().unwrap().get(&url).cloned();
                    let Some(buf) = hit.or_else(|| fetch(&url)) else { continue };
                    cache.lock().unwrap().insert(url.clone(), buf.clone());
                    on_ready(url, buf);
                }
            });
        }
        Covers { tx, cache, on_ready }
    }

    /// So entrega se a capa ja esta no cache (sem rede): preenche linhas que chegaram depois.
    pub fn request_cached(&self, url: &str) {
        let hit = self.cache.lock().unwrap().get(url).cloned();
        if let Some(buf) = hit {
            (self.on_ready)(url.to_owned(), buf);
        }
    }

    pub fn request(&self, url: &str) {
        if !url.is_empty() {
            let _ = self.tx.send(url.to_owned());
        }
    }
}
