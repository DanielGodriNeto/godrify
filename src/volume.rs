//! Logica pura do volume: nivel do icone, mute/unmute e passo da roda do mouse.

/// Percentual -> nivel do icone: 0 mudo, 1 baixo (1-33), 2 medio (34-66), 3 alto (67-100).
pub fn icon_level(pct: u8) -> i32 {
    match pct {
        0 => 0,
        1..=33 => 1,
        34..=66 => 2,
        _ => 3,
    }
}

/// Clique no icone: (novo volume, nivel guardado). Com som, guarda e zera; mudo, restaura (50 se nada guardado).
pub fn toggle_mute(current: u8, stored: Option<u8>) -> (u8, Option<u8>) {
    if current > 0 {
        return (0, Some(current));
    }
    (stored.filter(|&s| s > 0).unwrap_or(50), None)
}

/// Roda do mouse: soma `delta` e limita a 0-100.
pub fn wheel_step(current: u8, delta: i32) -> u8 {
    (current as i32 + delta).clamp(0, 100) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_level_boundaries() {
        let got: Vec<i32> = [0, 1, 33, 34, 66, 67, 100].map(icon_level).to_vec();
        assert_eq!(got, [0, 1, 1, 2, 2, 3, 3]);
    }

    #[test]
    fn mute_stores_and_restores() {
        assert_eq!(toggle_mute(70, None), (0, Some(70)));
        assert_eq!(toggle_mute(0, Some(70)), (70, None));
        assert_eq!(toggle_mute(0, None), (50, None));
        assert_eq!(toggle_mute(0, Some(0)), (50, None));
    }

    #[test]
    fn wheel_clamps() {
        assert_eq!(wheel_step(50, 5), 55);
        assert_eq!(wheel_step(98, 5), 100);
        assert_eq!(wheel_step(3, -5), 0);
    }
}
