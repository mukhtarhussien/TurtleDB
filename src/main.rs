use axum::{
    extract::{Path, Query, State},
    response::Html,
    routing::get,
    Router,
};
use serde::Deserialize;
use serde_json::Value;
use sqlx::{postgres::PgPoolOptions, PgPool};
use std::{env, net::SocketAddr};

#[derive(Clone)]
struct AppState {
    pool: PgPool,
}

#[derive(Deserialize)]
struct SearchParams {
    q: Option<String>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();

    let database_url = env::var("DATABASE_URL")
        .map_err(|_| anyhow::anyhow!("DATABASE_URL is missing. Set it in .env or the environment."))?;

    let port: u16 = env::var("PORT")
        .unwrap_or_else(|_| "8080".to_string())
        .parse()
        .unwrap_or(8080);

    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&database_url)
        .await?;

    // Verify the connection before starting the HTTP server.
    sqlx::query("SELECT 1").execute(&pool).await?;

    let state = AppState { pool };
    let app = Router::new()
        .route("/", get(index))
        .route("/table/{schema}/{table}", get(show_table))
        .route("/search", get(global_search))
        .with_state(state);

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("Turtle Database is running at http://{addr}");
    axum::serve(listener, app).await?;

    Ok(())
}

async fn index(State(state): State<AppState>) -> Html<String> {
    match list_tables(&state.pool).await {
        Ok(tables) => {
            let mut body = String::new();
            body.push_str("<h2>Database tables</h2><ul class='tables'>");
            for (schema, table) in tables {
                let href = format!("/table/{}/{}", url_segment(&schema), url_segment(&table));
                body.push_str(&format!(
                    "<li><a href=\"{}\">{}.{} </a></li>",
                    href, escape(&schema), escape(&table)
                ));
            }
            body.push_str("</ul>");
            page("Overview", body)
        }
        Err(err) => page("Database error", format!("<pre>{}</pre>", escape(&err.to_string()))),
    }
}

async fn show_table(
    State(state): State<AppState>,
    Path((schema, table)): Path<(String, String)>,
) -> Html<String> {
    if !valid_identifier(&schema) || !valid_identifier(&table) {
        return page("Invalid table", "<p>Invalid schema or table name.</p>".into());
    }

    let sql = format!(
        "SELECT to_jsonb(t) AS row_data FROM {}.{} AS t LIMIT 100",
        quote_ident(&schema),
        quote_ident(&table)
    );

    match sqlx::query_scalar::<_, Value>(&sql).fetch_all(&state.pool).await {
        Ok(rows) => {
            let mut body = format!(
                "<h2>Table: {}.{}</h2><p>Showing up to 100 rows. Read-only preview.</p>",
                escape(&schema), escape(&table)
            );
            body.push_str(&render_rows(&rows));
            page(&format!("{}.{}", schema, table), body)
        }
        Err(err) => page("Query error", format!("<pre>{}</pre>", escape(&err.to_string()))),
    }
}

async fn global_search(
    State(state): State<AppState>,
    Query(params): Query<SearchParams>,
) -> Html<String> {
    let term = params.q.unwrap_or_default();
    if term.trim().is_empty() {
        return page("Search", "<p>Enter a word to search across text columns.</p>".into());
    }

    let pattern = format!("%{}%", term);
    let tables = match list_tables(&state.pool).await {
        Ok(t) => t,
        Err(err) => return page("Search error", format!("<pre>{}</pre>", escape(&err.to_string()))),
    };

    let mut body = format!(
        "<h2>Search results for: {}</h2>",
        escape(&term)
    );
    let mut total = 0usize;

    for (schema, table) in tables {
        let columns = match text_columns(&state.pool, &schema, &table).await {
            Ok(cols) => cols,
            Err(_) => continue,
        };
        if columns.is_empty() {
            continue;
        }

        let predicates = columns
            .iter()
            .map(|column| format!("CAST(t.{} AS TEXT) ILIKE $1", quote_ident(column)))
            .collect::<Vec<_>>()
            .join(" OR ");

        let sql = format!(
            "SELECT to_jsonb(t) AS row_data FROM {}.{} AS t WHERE ({}) LIMIT 20",
            quote_ident(&schema),
            quote_ident(&table),
            predicates
        );

        match sqlx::query_scalar::<_, Value>(&sql)
            .bind(&pattern)
            .fetch_all(&state.pool)
            .await
        {
            Ok(rows) if !rows.is_empty() => {
                total += rows.len();
                body.push_str(&format!(
                    "<h3>{}.{} — {} match(es)</h3>",
                    escape(&schema), escape(&table), rows.len()
                ));
                body.push_str(&render_rows(&rows));
            }
            _ => {}
        }
    }

    if total == 0 {
        body.push_str("<p>No matches found.</p>");
    } else {
        body.push_str(&format!("<p>Total matching rows shown: {total}</p>"));
    }

    page("Global search", body)
}

async fn list_tables(pool: &PgPool) -> Result<Vec<(String, String)>, sqlx::Error> {
    sqlx::query_as::<_, (String, String)>(
        r#"
        SELECT table_schema, table_name
        FROM information_schema.tables
        WHERE table_type = 'BASE TABLE'
          AND table_schema NOT IN ('pg_catalog', 'information_schema')
        ORDER BY table_schema, table_name
        "#
    )
    .fetch_all(pool)
    .await
}

async fn text_columns(
    pool: &PgPool,
    schema: &str,
    table: &str,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar::<_, String>(
        r#"
        SELECT column_name
        FROM information_schema.columns
        WHERE table_schema = $1
          AND table_name = $2
          AND data_type IN ('text', 'character varying', 'character', 'name')
        ORDER BY ordinal_position
        "#
    )
    .bind(schema)
    .bind(table)
    .fetch_all(pool)
    .await
}

fn render_rows(rows: &[Value]) -> String {
    if rows.is_empty() {
        return "<p>This table is empty.</p>".into();
    }

    let mut keys: Vec<String> = Vec::new();
    for row in rows {
        if let Some(object) = row.as_object() {
            for key in object.keys() {
                if !keys.contains(key) {
                    keys.push(key.clone());
                }
            }
        }
    }

    let mut html = String::from("<div class='table-wrap'><table><thead><tr>");
    for key in &keys {
        html.push_str(&format!("<th>{}</th>", escape(key)));
    }
    html.push_str("</tr></thead><tbody>");

    for row in rows {
        html.push_str("<tr>");
        for key in &keys {
            let value = row.get(key).map(display_value).unwrap_or_default();
            html.push_str(&format!("<td>{}</td>", escape(&value)));
        }
        html.push_str("</tr>");
    }

    html.push_str("</tbody></table></div>");
    html
}

fn display_value(value: &Value) -> String {
    match value {
        Value::Null => "NULL".into(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn page(title: &str, content: String) -> Html<String> {
    Html(format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title} · Turtle Database</title>
<style>
:root {{ color-scheme: light; font-family: system-ui, sans-serif; }}
body {{ margin: 0; background: #f5f6f7; color: #20242a; }}
header {{ background: #fff; border-bottom: 1px solid #ddd; padding: 14px 22px; display:flex; gap:20px; align-items:center; }}
header a {{ color: #20242a; text-decoration:none; font-weight:700; }}
main {{ max-width: 1100px; margin: 24px auto; padding: 0 16px; }}
.panel {{ background:#fff; border:1px solid #ddd; border-radius:7px; padding:18px; }}
form {{ display:flex; gap:8px; margin: 18px 0; }}
input {{ flex:1; min-width:0; padding:10px; border:1px solid #bbb; border-radius:5px; }}
button {{ padding:10px 16px; border:1px solid #333; background:#252a31; color:white; border-radius:5px; cursor:pointer; }}
.tables {{ columns: 2; padding-left:20px; }}
li {{ margin:8px 0; }}
a {{ color:#235a9f; }}
.table-wrap {{ overflow:auto; }}
table {{ border-collapse:collapse; width:100%; font-size:14px; }}
th,td {{ border:1px solid #ddd; padding:9px 11px; text-align:left; white-space:nowrap; }}
th {{ background:#f0f1f2; }}
tr:nth-child(even) {{ background:#fafafa; }}
pre {{ white-space:pre-wrap; overflow-wrap:anywhere; }}
.muted {{ color:#666; font-size:13px; }}
</style>
</head>
<body>
<header><a href="/">Turtle Database</a><span class="muted">Local database browser</span></header>
<main>
<div class="panel">
<form action="/search" method="get">
<input name="q" placeholder="Search all tables..." aria-label="Search all tables">
<button type="submit">Search</button>
</form>
{content}
</div>
</main>
</body>
</html>"#,
        title = escape(title),
        content = content
    ))
}

fn quote_ident(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn valid_identifier(identifier: &str) -> bool {
    !identifier.is_empty() && identifier.len() <= 255 && !identifier.contains('\0')
}

fn escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn url_segment(input: &str) -> String {
    // Table/schema names are encoded for use as one URL path segment.
    input
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}
