//! Matematica das grades de cards ("Show all" e prateleiras): colunas e posicao de um indice.

/// Largura minima de um card; as colunas sao quantas cabem, todas com a mesma largura.
pub const MIN_CARD_W: f32 = 180.0;

pub fn columns(width: f32) -> i32 {
    columns_min(width, MIN_CARD_W)
}

/// Como `columns`, com outra largura minima de card (ex.: a grade da Library).
pub fn columns_min(width: f32, min_w: f32) -> i32 {
    ((width / min_w).floor() as i32).max(1)
}

pub fn row(index: i32, cols: i32) -> i32 {
    index / cols.max(1)
}

pub fn col(index: i32, cols: i32) -> i32 {
    index % cols.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_follow_width_and_never_drop_below_one() {
        assert_eq!(columns(0.0), 1);
        assert_eq!(columns(179.0), 1);
        assert_eq!(columns(180.0), 1);
        assert_eq!(columns(359.9), 1);
        assert_eq!(columns(360.0), 2);
        assert_eq!(columns(1000.0), 5);
        assert_eq!(columns(-50.0), 1);
    }

    #[test]
    fn columns_min_uses_the_given_card_width() {
        assert_eq!(columns_min(216.0, 100.0), 2);
        assert_eq!(columns_min(99.0, 100.0), 1);
        assert_eq!(columns_min(300.0, 100.0), 3);
    }

    #[test]
    fn row_and_col_of_an_index() {
        assert_eq!((row(0, 4), col(0, 4)), (0, 0));
        assert_eq!((row(3, 4), col(3, 4)), (0, 3));
        assert_eq!((row(4, 4), col(4, 4)), (1, 0));
        assert_eq!((row(10, 4), col(10, 4)), (2, 2));
        // Colunas invalidas nao dividem por zero.
        assert_eq!((row(5, 0), col(5, 0)), (5, 0));
    }
}
