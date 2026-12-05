fn push_field(out: &mut String, field: &str) {
    let needs_quotes = field.contains(',') || field.contains('"') || field.contains('\n');
    if needs_quotes {
        out.push('"');
        for ch in field.chars() {
            if ch == '"' {
                out.push('"');
            }
            out.push(ch);
        }
        out.push('"');
    } else {
        out.push_str(field);
    }
}

pub fn csv_line<T: AsRef<str>>(fields: &[T]) -> String {
    let mut out = String::new();
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        push_field(&mut out, field.as_ref());
    }
    out.push('\n');
    out
}

pub fn fmt2(value: f32) -> String {
    format!("{:.2}", value)
}

pub fn fmt_velocity_int(value: i8) -> String {
    value.to_string()
}

pub fn fmt_velocity_float(value: f32) -> String {
    if value.is_nan() {
        "NaN".to_string()
    } else if value.is_infinite() {
        if value > 0.0 {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        }
    } else {
        fmt2(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_only_when_required() {
        assert_eq!(
            csv_line(&["[LOG]", "12", "INFO", "a,b"]),
            "[LOG],12,INFO,\"a,b\"\n"
        );
        assert_eq!(csv_line(&["a\"b"]), "\"a\"\"b\"\n");
        assert_eq!(csv_line(&["a b"]), "a b\n");
    }

    #[test]
    fn formats_like_python() {
        assert_eq!(fmt2(12.0), "12.00");
        assert_eq!(fmt2(-3.5), "-3.50");
        assert_eq!(fmt_velocity_float(f32::NAN), "NaN");
        assert_eq!(fmt_velocity_float(f32::INFINITY), "Infinity");
        assert_eq!(fmt_velocity_float(f32::NEG_INFINITY), "-Infinity");
        assert_eq!(fmt_velocity_int(-5), "-5");
    }
}
