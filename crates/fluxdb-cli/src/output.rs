//! Output formatting for query results.

use comfy_table::{Table, ContentArrangement, Cell, Color, Attribute};
use serde_json::Value;

pub fn print_table(columns: &[String], rows: &[Vec<Value>]) {
    let mut table = Table::new();
    table.set_content_arrangement(ContentArrangement::Dynamic);
    table.set_header(columns.iter().map(|c| {
        Cell::new(c)
            .add_attribute(Attribute::Bold)
            .fg(Color::Cyan)
    }));

    for row in rows {
        table.add_row(row.iter().map(|v| match v {
            Value::Number(n) => Cell::new(n.to_string()),
            Value::String(s) => Cell::new(s),
            Value::Bool(b)   => Cell::new(b.to_string()),
            Value::Null      => Cell::new("-"),
            _                => Cell::new(v.to_string()),
        }));
    }

    println!("{table}");
}

pub fn print_json(value: &Value) {
    println!("{}", serde_json::to_string_pretty(value).unwrap_or_default());
}

pub fn print_csv(columns: &[String], rows: &[Vec<Value>]) {
    println!("{}", columns.join(","));
    for row in rows {
        let line: Vec<String> = row.iter().map(|v| match v {
            Value::String(s) => format!("\"{}\"", s.replace('"', "\"\"")),
            _ => v.to_string(),
        }).collect();
        println!("{}", line.join(","));
    }
}

pub fn print_error(msg: &str) {
    eprintln!("\x1b[31mError:\x1b[0m {msg}");
}

pub fn print_success(msg: &str) {
    println!("\x1b[32m✓\x1b[0m {msg}");
}
