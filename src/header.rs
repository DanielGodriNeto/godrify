//! Matematica do cabecalho de album/playlist/show/liked (SPEC §2 "Entity header").
//! O SPEC da so os extremos (largura 600..1024); entre eles a interpolacao e linear.

const MIN_W: f32 = 600.0;
const MAX_W: f32 = 1024.0;
/// Espaco acima da capa, livre para a barra do topo (64px sobrepostos).
const TOP_CLEAR: f32 = 48.0;

fn lerp(width: f32, min: f32, max: f32) -> f32 {
    let t = ((width - MIN_W) / (MAX_W - MIN_W)).clamp(0.0, 1.0);
    min + (max - min) * t
}

/// Margem do conteudo: 16, subindo para 24 (tambem o padding-bottom do cabecalho).
pub fn content_pad(width: f32) -> f32 {
    lerp(width, 16.0, 24.0)
}

/// Lado da capa: 128..232.
pub fn cover(width: f32) -> f32 {
    lerp(width, 128.0, 232.0)
}

/// Altura do cabecalho: 186..336, limitada a 30% da altura `vh`, mas nunca menor
/// que a capa + padding-bottom + `TOP_CLEAR` (senao a capa invade a barra do topo).
pub fn height(width: f32, vh: f32) -> f32 {
    let wanted = lerp(width, 186.0, 336.0).min(0.3 * vh);
    wanted.max(cover(width) + content_pad(width) + TOP_CLEAR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extremes_clamp_outside_the_documented_widths() {
        assert_eq!((cover(0.0), cover(600.0), cover(1024.0), cover(2000.0)), (128.0, 128.0, 232.0, 232.0));
        assert_eq!((content_pad(300.0), content_pad(1500.0)), (16.0, 24.0));
        assert_eq!(height(2000.0, 10_000.0), 336.0);
    }

    #[test]
    fn midpoint_is_linear() {
        assert_eq!(cover(812.0), 180.0);
        assert_eq!(content_pad(812.0), 20.0);
        assert_eq!(height(812.0, 10_000.0), 261.0);
    }

    #[test]
    fn height_is_limited_by_viewport_but_keeps_the_cover_clear() {
        // 30vh = 240 corta os 336, mas a capa de 232 + 24 + 48 pede 304.
        assert_eq!(height(1024.0, 800.0), 304.0);
        // 30vh = 330 corta os 336 e ainda cobre a capa.
        assert_eq!(height(1024.0, 1100.0), 330.0);
        // Largura minima: 186 sobe para 128 + 16 + 48 = 192.
        assert_eq!(height(600.0, 10_000.0), 192.0);
    }
}
