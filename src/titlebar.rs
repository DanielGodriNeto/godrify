//! Barra de titulo escura no Windows (como o Spotify); em outros sistemas nao faz nada.
use slint::Window;

#[cfg(windows)]
pub fn darken(window: &Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};

    // O HWND so existe depois do show: mostra antes de pedir o handle.
    if window.show().is_err() {
        return;
    }
    let binding = window.window_handle();
    let Ok(handle) = binding.window_handle() else { return };
    let RawWindowHandle::Win32(h) = handle.as_raw() else { return };
    let hwnd = h.hwnd.get() as *mut core::ffi::c_void;
    let dark: i32 = 1;
    let black: u32 = 0x0000_0000; // COLORREF 0x00BBGGRR
    // SAFETY: hwnd e valido (janela acabou de ser mostrada) e os ponteiros apontam para locais com o tamanho informado.
    unsafe {
        DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, (&raw const dark).cast(), 4);
        DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR as u32, (&raw const black).cast(), 4);
    }
}

#[cfg(not(windows))]
pub fn darken(_window: &Window) {}
