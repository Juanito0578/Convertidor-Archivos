use crate::{Error, Format, Result};
use serde_json::{Map, Value};

pub(crate) fn convert(input: &[u8], from: Format, to: Format) -> Result<Vec<u8>> {
    let value = parse(input, from)?;
    emit(&value, to).map(String::into_bytes)
}

fn parse(input: &[u8], from: Format) -> Result<Value> {
    let err = |m: String| Error::decode(from, m);
    match from.ext() {
        "json" => serde_json::from_slice(input).map_err(|e| err(e.to_string())),
        "yaml" => serde_yaml::from_slice(input).map_err(|e| err(e.to_string())),
        "toml" => {
            let s = std::str::from_utf8(input).map_err(|e| err(e.to_string()))?;
            toml::from_str::<Value>(s).map_err(|e| err(e.to_string()))
        }
        "csv" => parse_csv(input, b',').map_err(|e| err(e.to_string())),
        "tsv" => parse_csv(input, b'\t').map_err(|e| err(e.to_string())),
        "xlsx" | "xlsm" | "xls" | "ods" => parse_sheet(input).map_err(err),
        _ => unreachable!(),
    }
}

/// Primera hoja de una hoja de cálculo como lista de objetos: la primera fila no vacía son los
/// nombres de columna.
fn parse_sheet(input: &[u8]) -> std::result::Result<Value, String> {
    use calamine::{Data, Reader};
    let mut wb = calamine::open_workbook_auto_from_rs(std::io::Cursor::new(input.to_vec()))
        .map_err(|e| e.to_string())?;
    let name = wb
        .sheet_names()
        .first()
        .cloned()
        .ok_or("el libro no tiene hojas")?;
    let range = wb.worksheet_range(&name).map_err(|e| e.to_string())?;
    let to_value = |d: &Data| -> Value {
        match d {
            Data::Empty => Value::Null,
            Data::String(s) => Value::String(s.clone()),
            Data::Float(f) => {
                if f.fract() == 0.0 && f.abs() < 9.0e15 {
                    Value::from(*f as i64)
                } else {
                    serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number)
                }
            }
            Data::Int(i) => Value::from(*i),
            Data::Bool(b) => Value::Bool(*b),
            other => Value::String(other.to_string()),
        }
    };
    let mut rows = range
        .rows()
        .filter(|r| r.iter().any(|c| !matches!(c, Data::Empty)));
    let Some(head) = rows.next() else {
        return Ok(Value::Array(Vec::new()));
    };
    // Nombres de columna únicos y nunca vacíos.
    let mut names: Vec<String> = Vec::new();
    for (i, c) in head.iter().enumerate() {
        let mut n = match c {
            Data::Empty => format!("columna {}", i + 1),
            other => other.to_string(),
        };
        while names.contains(&n) {
            n = format!("{n} ({})", i + 1);
        }
        names.push(n);
    }
    let out = rows
        .map(|r| {
            let mut obj = Map::new();
            for (n, c) in names.iter().zip(r.iter()) {
                obj.insert(n.clone(), to_value(c));
            }
            Value::Object(obj)
        })
        .collect();
    Ok(Value::Array(out))
}

fn emit(value: &Value, to: Format) -> Result<String> {
    let err = |m: String| Error::encode(to, m);
    match to.ext() {
        "json" => serde_json::to_string_pretty(value)
            .map(|s| s + "\n")
            .map_err(|e| err(e.to_string())),
        "yaml" => serde_yaml::to_string(value).map_err(|e| err(e.to_string())),
        "toml" => {
            // TOML solo admite una tabla en la raíz y no tiene `null`.
            let clean = strip_nulls(value);
            let root = if clean.is_object() {
                clean
            } else {
                serde_json::json!({ "data": clean })
            };
            toml::to_string_pretty(&root).map_err(|e| err(e.to_string()))
        }
        "csv" => emit_csv(value, b',').map_err(err),
        "tsv" => emit_csv(value, b'\t').map_err(err),
        _ => unreachable!(),
    }
}

fn parse_csv(input: &[u8], delimiter: u8) -> std::result::Result<Value, csv::Error> {
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .flexible(true)
        .from_reader(input);
    let headers = rdr.headers()?.clone();
    let mut rows = Vec::new();
    for rec in rdr.records() {
        let rec = rec?;
        let mut obj = Map::new();
        for (h, field) in headers.iter().zip(rec.iter()) {
            obj.insert(h.to_string(), infer(field));
        }
        rows.push(Value::Object(obj));
    }
    Ok(Value::Array(rows))
}

/// Convierte el texto de una celda en número o booleano cuando es inequívoco.
fn infer(s: &str) -> Value {
    if let Ok(i) = s.parse::<i64>() {
        // "007" o "+1" se conservan como texto para no perder información.
        if i.to_string() == s {
            return Value::from(i);
        }
    } else if let Ok(f) = s.parse::<f64>() {
        if f.is_finite() && s.contains('.') && !s.ends_with('.') && !s.starts_with('.') {
            return Value::from(f);
        }
    }
    match s {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        _ => Value::String(s.to_string()),
    }
}

fn cell(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

fn emit_csv(value: &Value, delimiter: u8) -> std::result::Result<String, String> {
    let rows = match value {
        Value::Array(rows) => rows.as_slice(),
        Value::Object(_) => std::slice::from_ref(value),
        _ => return Err("CSV necesita una lista de objetos o de listas".into()),
    };

    let mut wtr = csv::WriterBuilder::new()
        .delimiter(delimiter)
        .from_writer(Vec::new());
    let e = |e: csv::Error| e.to_string();

    if rows.iter().all(Value::is_object) {
        // Columnas en orden de primera aparición.
        let mut headers: Vec<&str> = Vec::new();
        for r in rows {
            for k in r.as_object().unwrap().keys() {
                if !headers.contains(&k.as_str()) {
                    headers.push(k);
                }
            }
        }
        wtr.write_record(&headers).map_err(e)?;
        for r in rows {
            let obj = r.as_object().unwrap();
            wtr.write_record(
                headers
                    .iter()
                    .map(|h| obj.get(*h).map(cell).unwrap_or_default()),
            )
            .map_err(e)?;
        }
    } else if rows.iter().all(Value::is_array) {
        for r in rows {
            wtr.write_record(r.as_array().unwrap().iter().map(cell))
                .map_err(e)?;
        }
    } else {
        return Err("las filas deben ser todas objetos o todas listas".into());
    }

    let bytes = wtr.into_inner().map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

/// Quita los `null` (TOML no puede representarlos): claves con valor nulo y elementos nulos de listas.
fn strip_nulls(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .filter(|(_, x)| !x.is_null())
                .map(|(k, x)| (k.clone(), strip_nulls(x)))
                .collect(),
        ),
        Value::Array(a) => {
            Value::Array(a.iter().filter(|x| !x.is_null()).map(strip_nulls).collect())
        }
        Value::Null => Value::Object(Map::new()),
        other => other.clone(),
    }
}
