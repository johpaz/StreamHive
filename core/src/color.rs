//! Ayudas de color de las pantallas (`frontend/src/slate-art.ts`): solo la parte pura, sin canvas.

/// Canales RGB como enteros, igual que el original (una mezcla con `t` fuera de 0–1 puede salirse de 0–255).
pub type Rgb = [i32; 3];

/// `Math.round` de JavaScript: los .5 suben (en negativos, hacia cero), a diferencia de `f64::round`.
pub(crate) fn js_round(x: f64) -> i32 {
    (x + 0.5).floor() as i32
}

/// `#rrggbb` (sin distinguir mayúsculas); cualquier otra cosa da el fondo por defecto `#101923`.
pub fn hex_to_rgb(hex: &str) -> Rgb {
    let b = hex.as_bytes();
    let valid = b.len() == 7 && b[0] == b'#' && b[1..].iter().all(u8::is_ascii_hexdigit);
    let n = u32::from_str_radix(if valid { &hex[1..] } else { "101923" }, 16).unwrap_or(0x101923);
    [((n >> 16) & 255) as i32, ((n >> 8) & 255) as i32, (n & 255) as i32]
}

/// Mezcla lineal: `t = 0` da `a`, `t = 1` da `b`.
pub fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let m = |i: usize| js_round(a[i] as f64 + (b[i] - a[i]) as f64 * t);
    [m(0), m(1), m(2)]
}

/// Gira el tono conservando saturación y luz: el segundo color del estilo Aurora.
pub fn shift_hue([r, g, b]: Rgb, degrees: f64) -> Rgb {
    let (rf, gf, bf) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let (max, min) = (rf.max(gf).max(bf), rf.min(gf).min(bf));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return [r, g, b];
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == rf { ((gf - bf) / d) % 6.0 } else if max == gf { (bf - rf) / d + 2.0 } else { (rf - gf) / d + 4.0 };
    let h = ((h * 60.0 + degrees) % 360.0 + 360.0) % 360.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (p, q, t) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [js_round((p + m) * 255.0), js_round((q + m) * 255.0), js_round((t + m) * 255.0)]
}

/// `parseInt(texto, 16)` de JavaScript: espacios iniciales, signo opcional, prefijo `0x` opcional y
/// los dígitos hexadecimales del principio (el resto se ignora). `None` equivale a `NaN`.
pub(crate) fn parse_int_hex(s: &str) -> Option<i64> {
    let s = s.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    let (neg, s) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    let digits: String = s.chars().take_while(char::is_ascii_hexdigit).collect();
    if digits.is_empty() {
        return None;
    }
    let v = i64::from_str_radix(&digits, 16).ok()?;
    Some(if neg { -v } else { v })
}

/// `texto.slice(from, to)` de JavaScript, que cuenta unidades UTF-16 y no caracteres.
pub(crate) fn js_slice(s: &str, from: usize, to: usize) -> String {
    let u: Vec<u16> = s.encode_utf16().collect();
    let to = to.min(u.len());
    if from >= to { String::new() } else { String::from_utf16_lossy(&u[from..to]) }
}

/// Tinta legible sobre el color de fondo elegido: oscura sobre fondos claros, clara sobre oscuros.
pub fn ink_for(background: &str) -> &'static str {
    let channel = |at: usize| parse_int_hex(&js_slice(background, at, at + 2)).unwrap_or(0) as f64;
    let light = 0.299 * channel(1) + 0.587 * channel(3) + 0.114 * channel(5) > 150.0;
    if light { "#10151c" } else { "#f5f8fa" }
}
