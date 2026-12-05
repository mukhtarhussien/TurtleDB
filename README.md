# Turtle Database

A small Rust + HTML database browser for PostgreSQL.

## Current MVP

- Starts a local web server.
- Connects using `DATABASE_URL`.
- Discovers tables and columns through `information_schema`.
- Displays up to 100 rows from a selected table.
- Searches text columns across all discovered tables.
- Uses read-only queries for browsing and searching.

## Requirements

- Rust stable toolchain
- PostgreSQL database credentials with permission to read the target tables

## Run

Copy `.env.example` to `.env`, then set your connection string:

```env
DATABASE_URL=postgresql://user:password@host:5432/database
PORT=8080
```

Start the application:

```bash
cargo run
```

Open:

```text
http://127.0.0.1:8080
```

Or set the environment variables directly:

```bash
DATABASE_URL='postgresql://user:password@host:5432/database' cargo run
```

## Important scope

This first version is deliberately read-only. It does not edit, insert, delete, or alter database records yet. Those operations should be added with explicit write-mode activation, parameterized values, and confirmation for destructive changes.

The global search currently scans text-like columns (`text`, `varchar`, `char`, and `name`) and returns up to 20 matching rows per table.

## Security

- The HTTP server binds to `127.0.0.1` only.
- Do not expose this server to a public network without authentication and additional security controls.
- Keep `.env` out of version control.
- Use a database account with read-only permissions for this version.
