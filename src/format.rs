//! Formato de numeros, tamanos y tiempos en espanol (coma decimal, punto de millares).

/// Miles con punto: 1234567 -> "1.234.567".
pub fn num(n: u64) -> String {
    let s = n.to_string();
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in b.iter().enumerate() {
        if i > 0 && (b.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(*c as char);
    }
    out
}

/// Dos decimales con coma: 3.5 -> "3,50".
pub fn dec2(v: f64) -> String {
    format!("{:.2}", v).replace('.', ",")
}


/// Tamano legible: 1536 -> "1,50 KB".
pub fn bytes(n: u64) -> String {
    const U: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut v = n as f64;
    let mut i = 0usize;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{} B", n)
    } else {
        format!("{} {}", dec2(v), U[i])
    }
}


/// Velocidad: "12,34 MB/s".
pub fn speed(bps: f64) -> String {
    if !bps.is_finite() || bps <= 0.0 {
        return "—".to_string();
    }
    format!("{}/s", bytes(bps as u64))
}

/// Duracion: "1 h 05 min 09 s", "2 min 03 s", "7 s".
pub fn duration(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "—".to_string();
    }
    let t = secs.round() as u64;
    let (h, m, s) = (t / 3600, (t % 3600) / 60, t % 60);
    if h > 0 {
        format!("{} h {} min {} s", h, m, s)
    } else if m > 0 {
        format!("{} min {} s", m, s)
    } else {
        format!("{} s", s)
    }
}

/// Porcentaje 0..=100 como f32 para barras de progreso.
pub fn pct(done: u64, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }
    ((done as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
}

/// Acorta una ruta o un nombre para que quepa en una columna, conservando el final.
pub fn ellipsize(s: &str, max_chars: usize) -> String {
    let n = s.chars().count();
    if n <= max_chars {
        return s.to_string();
    }
    if max_chars <= 3 {
        return "...".to_string();
    }
    let keep = max_chars - 3;
    let head_len = keep / 3;
    let tail_len = keep - head_len;
    let head: String = s.chars().take(head_len).collect();
    let tail: String = s.chars().skip(n - tail_len).collect();
    format!("{}...{}", head, tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn miles() {
        assert_eq!(num(0), "0");
        assert_eq!(num(999), "999");
        assert_eq!(num(1000), "1.000");
        assert_eq!(num(1234567), "1.234.567");
    }

    #[test]
    fn tamanos() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(1024), "1,00 KB");
        assert_eq!(bytes(1536), "1,50 KB");
        assert_eq!(bytes(1024 * 1024 * 3), "3,00 MB");
    }

    #[test]
    fn tiempos() {
        assert_eq!(duration(7.0), "7 s");
        assert_eq!(duration(63.0), "1 min 3 s");
        assert_eq!(duration(3661.0), "1 h 1 min 1 s");
        assert_eq!(duration(f64::INFINITY), "—");
    }

    #[test]
    fn acortar() {
        assert_eq!(ellipsize("corto", 10), "corto");
        assert!(ellipsize("una/ruta/muy/muy/larga/archivo.txt", 20).chars().count() <= 20);
    }
}
